#!/usr/bin/env python3
"""Offline GPU interval diagnostic for one M7 run and one calibrated timestamp domain.

python3 -ISB designs/tools/m7_gpu.py schedule.json frames.jsonl

Schedule (derived independently of timing probes). Entries in plan are
[consecutive frame count, active layout ID]. Names can repeat. Position within
a layout identifies the physical pass instance, regardless of timestamp order.
{"run":"r1","first":7,"period_ns":[5,2],"layouts":{"a":["Skin","UI","UI"]},
 "plan":[[2,"a"]]}

One object per expected frame, in logical order after draining readbacks
{"run":"r1","frame":7,"layout":"a","bounds":[0,12],"pairs":[[5,9],[1,6],null]}
{"run":"r1","frame":8,"layout":"a","bounds":[7,19],"pairs":[[9,10],[9,11],[11,18]]}

Use raw unsigned ticks with no wrap or disjoint query. bounds must bracket
the whole GPU frame independently, even for a layout without timed passes.
null marks a known untimed pass. A zero-width interval is counted separately.
Coverage uses the union of the measured pairs. Uncovered time can include
missing work or idle time. Solo ticks count time covered only by that pair
among the measured pairs. Neither is a causal attribution or a verdict.
period_ns and wall_p95_ns are exact [numerator, denominator] values. All
totals sum within frames, even if frames overlap. This projection cannot
validate schedule provenance, clock calibration, bounds or workload parity.

--resolve-cost compares logical transfer counts for one M6-style query
set per frame. Use only when null means no writes, and every written pair
decoded. Split submissions with separate timers need separate projections.
--families groups equal pass labels across layouts. Freeze those labels
before capture. One untimed invocation withholds that family's union p95.

python3 -ISB designs/tools/m7_gpu.py --desktop-high

Print the Desktop-High traffic ledger instead. See desktop_high_ledger().
"""
import argparse
from fractions import Fraction
from heapq import heappush, heappushpop
import json
from pathlib import Path


INVALID_TICK = (1 << 64) - 1
MAX_PAIRS = 4096 // 2
ALIGNMENT = 256
PAIR_BYTES = 16
SCHEDULE_FIELDS = dict.fromkeys("run first period_ns layouts plan".split()).keys()
FRAME_FIELDS = dict.fromkeys("run frame layout bounds pairs".split()).keys()
OPTIONAL_FRAME_FIELDS = frozenset({"submission_id"})


def _unique(entries):
    value = {}
    for key, item in entries:
        if key in value:
            raise ValueError(f"duplicate field {key!r}")
        value[key] = item
    return value


def _read(decoder, text, keys, where, optional_keys=frozenset()):
    # Reuse the run's decoder on ordinary text. Keep json.loads' handling
    # of binary encodings and its specific error for a leading text BOM.
    if isinstance(text, str) and not text.startswith("\ufeff"):
        row = decoder.decode(text)
    elif isinstance(text, (str, bytes, bytearray)):
        row = json.loads(text, object_pairs_hook=_unique)
    else:
        raise ValueError(f"expected JSON text for {where}")
    if not isinstance(row, dict):
        raise ValueError(f"{where} requires exactly {' '.join(keys)}")
    present = row.keys()
    if not (keys <= present and present <= (keys | optional_keys)):
        raise ValueError(f"{where} requires exactly {' '.join(keys)}")
    return row


def _label(text):
    if not isinstance(text, str) or not text or not text.isascii() or not text.isprintable() or text != text.strip():
        raise ValueError("expected a nonempty printable ASCII label with no outer spaces")
    return text


def _number(value, lo=0, hi=INVALID_TICK):
    if type(value) is not int or not lo <= value <= hi:
        raise ValueError(f"expected an integer in [{lo}, {hi}]")
    return value


# Internal extents. The capacity 6.4 test sets the output extent equal to them.
EXTENTS = {"DH": (2560, 1440), "DL": (1920, 1080), "MH": (1600, 740)}
# Peak external traffic in bytes a frame, capacity 1.1. The caps do not move.
TRAFFIC_CAPS = {"DH": 270_000_000, "DL": 170_000_000, "MH": 90_000_000}
# Printed estimates [E], contents not itemised. No script derives them.
PRINTED_PEAKS = {"DH": 259_500_000, "DL": 159_500_000, "MH": 81_700_000}


def bloom_upsample(levels, stride):
    """Bytes of the separate-target return passes over four level extents.

    Each pass reads its smaller result and the reduced level, then writes the
    new one: m3 read + 3 x (m2 + m1) + 2 x m0. The combine read of m0 is apart.
    """
    m0, m1, m2, m3 = (w*h for w, h in levels)
    return stride * (m3 + 3*(m2 + m1) + 2*m0)


def bloom_levels(tier):
    w, h = EXTENTS[tier]
    return tuple((w >> i, h >> i) for i in range(1, 5))


def peak_with_return(tier):
    """Printed peak plus the return traffic, for the case that it is not inside."""
    return PRINTED_PEAKS[tier] + bloom_upsample(bloom_levels(tier), 4)


def desktop_high_ledger():
    """Logical bytes of the listed Desktop-High surfaces, never DRAM counters.

    One event is one full transfer of a stored surface: its write, or one later
    pass that reads it. The surfaces are those of the capacity 6.4 table, the
    RGBA16F scene color, the half-size soft color, linear depth, the two
    shadow page pools, the swapchain and the R11 bloom chain. XeGTAO, GI,
    geometry, textures, UI and blend reloads are not listed, so
    the sum is a floor before compression and cache hits. A sum over the cap is
    not a measurement of DRAM, but it is no pass either. The bloom events start
    with the full-size prefilter read, so listed_without_bloom leaves it out.
    It is a floor too: under the cap, it is still no pass.
    """
    w, h = EXTENTS["DH"]
    pixels = w*h
    roles = dict(f4_write=4*pixels, f4_read=4*pixels,
                 velocity_write=4*pixels, velocity_read=4*pixels,
                 depth_write=4*pixels, previous_depth_read=4*pixels,
                 scene_write=8*pixels, scene_temporal_read=8*pixels,
                 history_write=4*pixels, previous_history_read=4*pixels,
                 display_write=8*pixels, display_read=8*pixels, swapchain_write=4*pixels,
                 linear_depth_source_read=4*pixels, scene_depth_test_read=4*pixels,
                 temporal_depth_read=4*pixels, soft_write=2*pixels, soft_read=2*pixels,
                 shadow_pools_write=2*384*8_192, shadow_pools_read=2*384*8_192)
    levels = bloom_levels("DH")
    # Four R16F levels with the extents of the bloom levels.
    roles["linear_depth_write"] = roles["linear_depth_read"] = 2*sum(a*b for a, b in levels)
    frame = sum(roles.values())
    roles["bloom_prefilter_read"] = 8*pixels
    for i, (w, h) in enumerate(levels):
        roles[f"m{i}_write"] = 4*w*h
        if i + 1 < len(levels):
            roles[f"m{i}_reduce_read"] = 4*w*h
    roles["bloom_upsample"] = bloom_upsample(levels, 4)
    roles["bloom_combine_read"] = 4*levels[0][0]*levels[0][1]
    listed, cap = sum(roles.values()), TRAFFIC_CAPS["DH"]
    return dict(status="logical payload floor [E], not a DRAM measurement", cap=cap, events=roles,
                listed=listed, listed_without_bloom=frame, over_cap=max(0, listed-cap),
                printed=PRINTED_PEAKS["DH"], printed_contents="not itemised",
                printed_with_return=peak_with_return("DH"),
                verdict="open" if listed <= cap else "over the cap, open")


def thermal_bloom(source):
    """(Physical, valid) texel extents for each mip of the fixed ML parent.

    Use only fully covered integer texels of the resolved image. M0 uses
    ceil-half so the prefilter can include an odd tail. Hardware mip sizes
    floor-halve thereafter. Each reduction must fold any tail into its edge.
    """
    if type(source) is not tuple or len(source) != 2:
        raise ValueError("expected two covered extents")
    w = (_number(source[0], 1, 1280)+1)//2
    h = (_number(source[1], 1, 590)+1)//2
    return tuple(((640 >> i, 295 >> i), (max(1, w >> i), max(1, h >> i)))
                 for i in range(4))


def ml_pixel_payloads(*, optical_format="RG11B10Float", include_reads=False):
    """Logical bytes for selected 1280×590 stress events, never DRAM counters.

    A store and two *separate* cold reads of the same surface are three
    events. Portal and bloom M0 may reuse backing after the last portal read.
    This costs two writes. There is no half-resolution soft pass with a portal.
    The default preserves the independent R11 sensitivity. Use the shared
    attachment format of the selected portal and bloom programs for a replay.
    Set include_reads=True (or call ml_pixel_payloads_complete) to include the
    17B portal_read and 17D bloom_combine_read events explicitly.
    """
    units = {"RG11B10Float": 4, "RGBA16Float": 8}
    if type(optical_format) is not str or optical_format not in units:
        raise ValueError("unsupported portal and bloom format")
    if type(include_reads) is not bool:
        raise ValueError("include_reads must be boolean")
    stride = units[optical_format]
    pixels = 1280 * 590
    roles = dict(color4_write=4*8*pixels, depth4_write=4*4*pixels,
                 resolve_write=8*pixels, grade_read=8*pixels,
                 prefilter_read=8*pixels, display_write=4*pixels)
    levels = thermal_bloom((1280, 590))
    w, h = levels[0][0]
    roles["portal_write"] = w*h*stride
    if include_reads:
        roles["portal_read"] = w*h*stride
    for i, ((w, h), (vw, vh)) in enumerate(levels):
        roles[f"m{i}_write"] = w*h*stride
        if i + 1 < len(levels):
            roles[f"m{i}_reduce_read"] = vw*vh*stride
    if include_reads:
        vw, vh = levels[0][1]
        roles["bloom_combine_read"] = vw*vh*stride
    return roles


def ml_pixel_payloads_complete(
    *,
    optical_format="RG11B10Float",
    memoryless_msaa=False,
    shadow_dims=(704, 704),
    p03_depth_format="Depth32Float",
):
    """Honest full 1280×590 ML DRAM payload table (P2-D39-06 + RT-01 + PROTO-H07 fix).

    Includes portal_read, bloom_combine_read, P03 prepass (write/read/depth, D32F by
    default as D39 selects), full 9-level C6 Hi-Z mip pyramid, bloom upsample
    (`m3_read + 3*(m2+m1) + 2*m0`), the static and the dynamic ML shadow atlas
    (default `704×704` D16Unorm each, both written and read) and the
    geometry/texture bandwidth floor. When `memoryless_msaa=True` (TBDR on
    Apple/Mali/Adreno), color4_write and depth4_write remain on-chip in tile SRAM
    (0 external DRAM bytes), proving honest total ML DRAM stays below 60 MB/fr.
    """
    if type(memoryless_msaa) is not bool:
        raise ValueError("memoryless_msaa must be boolean")
    if type(shadow_dims) is not tuple or len(shadow_dims) != 2:
        raise ValueError("shadow_dims must be a (width, height) tuple")
    if p03_depth_format not in ("Depth32Float", "Depth16Unorm"):
        raise ValueError("unsupported P03 depth format")
    sw = _number(shadow_dims[0], 1, 8192)
    sh = _number(shadow_dims[1], 1, 8192)
    roles = ml_pixel_payloads(optical_format=optical_format, include_reads=True)
    if memoryless_msaa:
        roles["color4_write"] = 0
        roles["depth4_write"] = 0
    stride = 4 if optical_format == "RG11B10Float" else 8
    pixels = 1280 * 590
    levels = thermal_bloom((1280, 590))
    # P03 thin visibility/outline prepass (1x R32Uint ID + one depth export)
    roles["p03_write"] = 4 * pixels
    roles["p03_read"] = 4 * pixels
    roles["p03_depth"] = (4 if p03_depth_format == "Depth32Float" else 2) * pixels
    # C6 Hi-Z visibility crop full 9-level mip pyramid (256x128 down to 1x1, R32F R/W)
    roles["c6_crops"] = sum(2 * max(1, 256 >> i) * max(1, 128 >> i) * 4 for i in range(9))
    roles["bloom_upsample"] = bloom_upsample([extent for extent, _ in levels], stride)
    # Static and dynamic ML D16Unorm atlases, each with a write and a sample read
    roles["shadow_rw"] = 2 * 2 * (sw * sh * 2)
    # Geometry + compressed ASTC texture fetch floor (~8 MB/fr ML)
    roles["geo_tex_floor"] = 8 * 1024 * 1024
    return roles


def external_window_floor(frames, charges):
    """Necessary peak over short display schedules. No admission verdict.

    Each tuple names a distinct charge and gives first possible interval,
    exclusive end and external bytes. For each contiguous window count only
    work forced entirely inside. A straddling charge enters neither individual
    interval. The maximum average, rounded up, bounds at least one display.
    Counter coverage, disjoint domains and the dates need external proof.
    """
    _number(frames, 1, 256)
    by_start = [[] for _ in range(frames)]
    seen = set()
    for record in charges:
        if type(record) is not tuple or len(record) != 4:
            raise ValueError("malformed external charge")
        key, first, end, amount = record
        if _label(key) in seen:
            raise ValueError("duplicate external charge")
        seen.add(key)
        _number(first, 0, frames-1)
        _number(end, first+1, frames)
        by_start[first].append((end, _number(amount, 1)))
    if not seen:
        raise ValueError("missing external charges")
    deadlines = [0]*(frames+1)
    start, stop, demand = 0, frames, 0
    running_total = 0
    min_end = frames + 1
    max_end = 0
    for first in reversed(range(frames)):
        entries = by_start[first]
        if not entries:
            continue
        for end, amount in entries:
            deadlines[end] += amount
            running_total += amount
            if end < min_end:
                min_end = end
            if end > max_end:
                max_end = end
        # Prune when total demand starting >= first cannot match current best rate even in length 1.
        if running_total * (stop - start) < demand:
            continue
        forced = 0
        lo_end = first + 1 if first + 1 > min_end else min_end
        # Any window ending past max_end has the same forced sum over a wider denominator.
        hi_end = max_end + 1 if demand else frames + 1
        span = stop - start
        for end in range(lo_end, hi_end):
            d = deadlines[end]
            if d:
                forced += d
                if forced * span >= demand * (end - first):
                    start, stop, demand = first, end, forced
                    span = stop - start
    return dict(first=start, end=stop, forced=demand, total=running_total,
                peak_floor=(demand+stop-start-1)//(stop-start))


def _two(pair):
    if not isinstance(pair, list) or len(pair) != 2:
        raise ValueError("expected an array of length two")
    return pair


def _interval(pair, bounds):
    left, right = _two(pair)
    _number(left, bounds[0], bounds[1])
    _number(right, left, bounds[1])
    return left, right


def _account(bounds, pairs, stats):
    """Sweep starts. Between successive starts only the two latest ends matter."""
    spans = []
    frontier = bounds[0]
    serial = True
    for index, (pair, item) in enumerate(zip(pairs, stats)):
        if pair is None:
            item["untimed"] += 1
            continue
        start, end = _interval(pair, bounds)
        if start == end:
            item["zero"] += 1
            continue
        item["gross_ticks"] += end - start
        spans.append((start, end, index))
        if start < frontier:
            serial = False
        frontier = end
    if not spans:
        return 0, 0
    if serial:
        # Only credit the prefix after checking every later start. The
        # final ordinal can overlap an arbitrarily early pass.
        solo = 0
        for start, end, index in spans:
            width = end - start
            stats[index]["solo_ticks"] += width
            solo += width
        return solo, 0
    spans.sort()
    spans.append((bounds[1], bounds[1], None))  # drain the final span
    previous = bounds[0]
    latest = second = previous
    owner = None
    solo = overlap = 0
    for start, end, index in spans:
        # Ends are clamped to the previous start. Coverage falls from
        # multiple to solo at second, then to zero at latest. Equal ends
        # retain multiplicity and contribute no solo time.
        overlap += min(start, second) - previous
        if start > second and latest > second:
            width = min(start, latest) - second
            stats[owner]["solo_ticks"] += width
            solo += width
        if end >= latest:
            second = max(start, latest)
            latest, owner = end, index
        elif end > second:
            second = end
        previous = start
    return solo, overlap


def resolve_runs(written):
    """Return (first graph ordinal, pair count, destination offset) for each resolve.

    Keep M6 query IDs 2*i and 2*i+1. Only destinations change. Use the
    recorder's actual written mask, never observed tick values or pass names.
    """
    if (not isinstance(written, (list, tuple)) or len(written) > MAX_PAIRS
            or not all(type(flag) is bool for flag in written)):
        raise ValueError("expected at most 2048 boolean query flags")
    runs = []
    end = i = 0
    while i < len(written):
        if not written[i]:
            i += 1
            continue
        first = i
        while i < len(written) and written[i]:
            i += 1
        start = (end + ALIGNMENT - 1) // ALIGNMENT * ALIGNMENT
        runs.append((first, i - first, start))
        end = start + PAIR_BYTES * (i - first)
    return runs


def _charge_resolve(cost, pairs):
    runs = resolve_runs([pair is not None for pair in pairs])
    if not runs:
        return
    first, count, offset = runs[-1]
    cost["copies_each_arm"] += 1
    cost["m6_resolves"] += sum(width for _, width, _ in runs)
    cost["m6_copy_bytes"] += (first + count) * ALIGNMENT
    cost["packed_resolves"] += len(runs)
    cost["packed_copy_bytes"] += offset + count * PAIR_BYTES


def _charge_family(family, ordinals, pairs, frame):
    """One duration per activated frame, including all repetitions."""
    spans = sorted(pairs[i] for i in ordinals if pairs[i] is not None)
    family["instances"] += len(ordinals)
    family["untimed"] += len(ordinals) - len(spans)
    family["incomplete_frames"] += int(len(spans) != len(ordinals))
    frontier = union = 0
    for start, end in spans:
        family["gross_ticks"] += end - start
        union += max(0, end - max(frontier, start))
        frontier = max(frontier, end)
    family["measured_union_ticks"] += union
    tail = family["_tail"]
    if family["untimed"]:
        tail.clear()
    elif len(tail) <= family["frames"] // 20:
        heappush(tail, (union, frame))
    else:
        heappushpop(tail, (union, frame))


def analyze(schedule_text, lines, *, resolve_cost=False, families=False, skip_unused_families=False):
    decoder = json.JSONDecoder(object_pairs_hook=_unique)
    s = _read(decoder, schedule_text, SCHEDULE_FIELDS, "schedule")
    run = _label(s["run"])
    first = _number(s["first"])
    num, den = _two(s["period_ns"])
    period = Fraction(_number(num, 1), _number(den, 1))
    layouts, plan = s["layouts"], s["plan"]
    if not isinstance(layouts, dict) or not layouts or not isinstance(plan, list) or not plan:
        raise ValueError("expected layouts and a nonempty plan")
    by_layout = {}
    for key, names in layouts.items():
        if not isinstance(names, list):
            raise ValueError("expected a list of pass names")
        by_layout[_label(key)] = dict(frames=0, passes=[
            dict(name=_label(name), untimed=0, zero=0, gross_ticks=0, solo_ticks=0)
            for name in names])
    frames = 0
    for block in plan:
        count, key = _two(block)
        if _label(key) not in by_layout:
            raise ValueError(f"unregistered layout {key}")
        frames += _number(count, 1)
        by_layout[key]["frames"] += count
        if first + frames - 1 > INVALID_TICK:
            raise ValueError("frame ID would wrap")

    if resolve_cost and any(len(by_layout[key]["passes"]) > MAX_PAIRS for _, key in plan):
        raise ValueError("expected at most 2048 active ordinals in one query set")

    # Exactly floor(N/20) entries follow nearest-rank p95 in sorted order.
    # Keep that tail plus its witness, breaking duration ties by frame ID.
    keep = frames // 20 + 1
    tail = []
    source = iter(lines)
    eof = object()
    expected = first
    total = solo = overlap = 0
    costs = dict(copies_each_arm=0, m6_resolves=0, m6_copy_bytes=0,
                 packed_resolves=0, packed_copy_bytes=0)
    if families:
        groups, summary = {}, {}
        for layout, record in by_layout.items():
            if skip_unused_families and record["frames"] == 0:
                continue
            groups[layout] = {}
            for i, item in enumerate(record["passes"]):
                groups[layout].setdefault(item["name"], []).append(i)
            for name in groups[layout]:
                family = summary.setdefault(name, dict(frames=0, instances=0, untimed=0, incomplete_frames=0,
                                                       gross_ticks=0, measured_union_ticks=0, _tail=[]))
                family["frames"] += record["frames"]
    submissions = {}
    for count, key in plan:
        stats = by_layout[key]["passes"]
        for _ in range(count):
            line = next(source, eof)
            if line is eof:
                raise ValueError(f"missing frame {expected}")
            try:
                row = _read(decoder, line, FRAME_FIELDS, "frame", OPTIONAL_FRAME_FIELDS)
                if row["run"] != run or row["layout"] != key or _number(row["frame"]) != expected:
                    raise ValueError("run, layout or frame order disagrees with schedule")
                bounds = _interval(row["bounds"], (0, INVALID_TICK - 1))
                if bounds[0] == bounds[1]:
                    raise ValueError("unresolved frame bounds")
                pairs = row["pairs"]
                if not isinstance(pairs, list) or len(pairs) != len(stats):
                    raise ValueError("expected a timestamp pair or null at each active ordinal")
                if "submission_id" in row:
                    sub_raw = row["submission_id"]
                    sub_key = str(_number(sub_raw)) if type(sub_raw) is int else _label(sub_raw)
                    sub = submissions.setdefault(sub_key, dict(frames=0, wall_ticks=0, first_frame=expected, last_frame=expected))
                    sub["frames"] += 1
                    sub["wall_ticks"] += bounds[1] - bounds[0]
                    sub["last_frame"] = expected
                alone, shared = _account(bounds, pairs, stats)
                if resolve_cost:
                    _charge_resolve(costs, pairs)
                if families:
                    for name, ordinals in groups[key].items():
                        _charge_family(summary[name], ordinals, pairs, expected)
            except ValueError as exc:
                raise ValueError(f"frame {expected}: {exc}") from exc
            solo += alone
            overlap += shared
            width = bounds[1] - bounds[0]
            total += width
            if len(tail) < keep:
                heappush(tail, (width, expected))
            else:
                heappushpop(tail, (width, expected))
            expected += 1
    if next(source, eof) is not eof:
        raise ValueError("unexpected frame after schedule end")
    p95, witness = tail[0]
    exact = period * p95
    extra = {}
    if resolve_cost:
        extra["resolve_cost"] = costs
    if families:
        for family in summary.values():
            tail = family.pop("_tail")
            family["union_p95_ticks"], family["union_p95_frame"] = tail[0] if tail else (None, None)
        extra["families"] = summary
    if submissions:
        extra["submissions"] = submissions
    return dict(run=run, qualification="unverified", frames=frames,
                period_ns=[period.numerator, period.denominator],
                wall_p95_ticks=p95, wall_p95_frame=witness,
                wall_p95_ns=[exact.numerator, exact.denominator],
                wall_ticks=total, solo_ticks=solo, overlap_ticks=overlap,
                uncovered_ticks=total - solo - overlap, layouts=by_layout, **extra)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("schedule", type=Path, nargs="?")
    parser.add_argument("frames", type=Path, nargs="?")
    parser.add_argument("--desktop-high", action="store_true", help="print the traffic ledger alone")
    parser.add_argument("--resolve-cost", action="store_true")
    parser.add_argument("--families", action="store_true")
    parser.add_argument("--skip-unused-families", action="store_true")
    args = parser.parse_args(argv)
    if args.desktop_high:
        if args.schedule or args.resolve_cost or args.families or args.skip_unused_families:
            parser.error("--desktop-high takes no other argument")
        print(json.dumps(desktop_high_ledger(), indent=2))
        return
    if args.frames is None:
        parser.error("schedule and frames are required")
    try:
        with args.frames.open(encoding="utf-8") as stream:
            result = analyze(args.schedule.read_text(encoding="utf-8"), stream,
                             resolve_cost=args.resolve_cost, families=args.families,
                             skip_unused_families=args.skip_unused_families)
    except (OSError, ValueError, RecursionError) as exc:
        parser.error(str(exc))
    print(json.dumps(result, sort_keys=True, indent=2))


if __name__ == "__main__":
    main()
