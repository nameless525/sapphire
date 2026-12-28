"""Join the early GVP1 slab writer with the alternate authenticated sources.

Offline proofs only. This report keeps the raw-source controls and gives
separate bounds when authorization, sidecar and W7 tests all hold.
"""
import argparse
from copy import deepcopy
from functools import lru_cache
from hashlib import sha256
from itertools import accumulate
import json
from pathlib import Path
import sys

if __package__:
    from . import m7_grid_transfer as grid, m7_gpu as gpu
    from . import test_m7_grid_source as writer, test_m7_gpu_traffic as traffic
    from . import test_m7_grid_ring as ring, test_m7_grid_lead as lead, test_m7_ui_strips as strips
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_grid_transfer as grid
    import m7_gpu as gpu
    import test_m7_grid_source as writer
    import test_m7_gpu_traffic as traffic
    import test_m7_grid_ring as ring
    import test_m7_grid_lead as lead
    import test_m7_ui_strips as strips


src, s, m = writer.source, grid.s, grid.m
PAYLOAD = grid.w.GROUP * grid.w.GROUPS
STREAM_HASH = "7670df243c5f82b9e33506b52573fdebe04df1675449b533a6887895c0be80dc"
_RING_VERIFY_ORIG = ring.verify
_STRIPS_TRIAL_ORIG = strips.trial
_STRIPS_SCREEN_HASH_ORIG = strips.SCREEN_HASH


@lru_cache(maxsize=1)
def _color_spill():
    return traffic.pixel_cases()["color_spill"]


@lru_cache(maxsize=1)
def _base_early():
    grant = grid.permit("early")
    frames = traffic.replay("early", True)
    releases = m.example_releases(m.timeline())
    source_releases = m.source_examples()
    return grant, frames, releases, source_releases


@lru_cache(maxsize=8)
def _ready_cached(gather_us):
    _, frames, _, _ = _base_early()
    return writer.guarded_ready(frames, gather_us=gather_us)


@lru_cache(maxsize=8)
def _ring_verify_cached(gather_us):
    return _RING_VERIFY_ORIG(gather_us=gather_us)


@lru_cache(maxsize=2)
def _exposure_cached(reread):
    _, frames, _, _ = _base_early()
    return _exposure(frames, reread)


@lru_cache(maxsize=2)
def _strips_trial_cached(dense):
    return _STRIPS_TRIAL_ORIG(dense=dense)


@lru_cache(maxsize=1)
def _transition_base():
    base = lead.permit()
    trace = lead.plan(base)
    stat = lead.assess(base, trace)
    raw = lead._bytes(trace)
    return base, trace, stat, raw


def _events(frames, reread):
    """Distinct traffic under one declared externalization assumption.

    Always pay the lookup, cold, second pass, staging read, fill and both
    copy directions. A direct W7 view removes only the private output
    write. Also model another sidecar pass and another decoded digest read.
    """
    for key, begin, end, n in traffic.events(frames, tight=True):
        if key.endswith(".raw_mesh"):
            count = frames[begin].count
            if n != count * grid.g.SLOT or end != begin+1:
                raise ValueError("unexpected mesh debit")
            yield key+".stored", begin, end, count*src.SLOT_BYTES
            yield key+".ordinal", begin, end, count*32
            if reread:
                yield key+".expand", begin, end, count*src.SLOT_BYTES
        elif ".output." in key:
            if reread:
                yield key+".digest", begin, end, n
        else:
            yield key, begin, end, n


def _exposure(frames, reread):
    charges = tuple(_events(frames, reread))
    size = len(frames)
    result = gpu.external_window_floor(size, charges)
    # Upper bound for *these terms only*. Each straddling event can be
    # charged to one display in full. Such maxima cannot be added together.
    # O(F + |C|) difference array + prefix accumulation (exact match to O(F*|C|)).
    diff = [0] * (size + 1)
    for _, a, b, n in charges:
        diff[a] += n
        diff[b] -= n
    per_display = list(accumulate(diff[:size]))
    top = max(per_display)
    forced = result["peak_floor"]
    unrelated = _color_spill()
    return dict(result, peak_if_concentrated=top, worst_display=per_display.index(top),
                max_uniform_other_possible=s.LIMIT-forced,
                max_uniform_other_guaranteed=s.LIMIT-top,
                hi0_min_excess=forced+s.HI0-s.LIMIT,
                color_spill_slack=s.LIMIT-unrelated-top)


def _proof(frames, ready, gather_us):
    """Verify all hash and timing fields against independently priced rows."""
    if ring.verify is _RING_VERIFY_ORIG and type(gather_us) is int:
        data = _ring_verify_cached(gather_us)
    else:
        data = ring.verify(gather_us=gather_us)
    expected = dict(written=m.GRID_BYTES, mappings=m.FRAMES,
                    stream=dict(stored_per_pass=67_123_424, copies=1056, staged=PAYLOAD,
                                sha256=STREAM_HASH),
                    screen=dict(frame=24, start=33_024, end=1_028_864, staged=995_840,
                                sha256=ring.SCREEN_HASH),
                    sha256=ring.RING_HASH, last_remap_us=frames[-1].remapped,
                    mapped=sum(f.mapping for f in frames),
                    peak_mapping=max(f.mapping for f in frames),
                    guarded_slack_us=min(f.submitted-r for f, r in zip(frames, ready)))
    if (type(data) is not dict or set(data) != set(expected)
            or any(type(k) is not str for k in data)):
        raise ValueError("incomplete mapping evidence")
    for k, target in expected.items():
        item = data[k]
        if type(target) is dict:
            if (type(item) is not dict or set(item) != set(target)
                    or any(type(name) is not str for name in item)
                    or any(not s._same(item[name], n) for name, n in target.items())):
                raise ValueError(f"incorrect {k} evidence")
        elif not s._same(item, target):
            raise ValueError(f"incorrect mapping {k}")
    return deepcopy(data)

def report(*, floor_banks=1, gather_us=0, extra=0, pressure=m.r.ml.GUARD):
    """Only this fixture, on its original early calendar. No roll-forward."""
    if type(extra) is not int or not 0 <= extra < 2**64:
        raise ValueError("invalid additional debit")
    grant, frames, releases, source_releases = _base_early()
    ready = _ready_cached(gather_us) if type(gather_us) is int else writer.guarded_ready(frames, gather_us=gather_us)
    if len(ready) != m.FRAMES:
        raise ValueError("absent ready date")
    price = grid.assess(grant, frames, releases,
                        source_releases=source_releases, pressure=pressure,
                        floor_banks=floor_banks, extra=extra+src.ROOT_BYTES)
    proof = _proof(frames, ready, gather_us)
    return dict(loading=price["loading"], settled=price["settled"],
                floor_banks=floor_banks, asset_debit=price["asset_debit"],
                root_before_display_zero=src.ROOT_BYTES,
                sidecars=len(s.SLABS)*src.SLOT_BYTES,
                raw_source_control=price["fully_disjoint"],
                mapped=price["mapped"], peak_mapping=price["peak_mapping"],
                proof=proof, gather_us=gather_us,
                guarded_slack_us=min(f.submitted-r for f, r in zip(frames, ready)),
                direct=deepcopy(_exposure_cached(False)), reread=deepcopy(_exposure_cached(True)))


# These labels represent separate build inputs. They cannot authorize a
# different screen under the original 57-display sidecar permit.
CONTROLS = ("8db372d679fbf5f6d64aa688454f5644f67785e69503e67957c524668a90d44a",
            "00bbd5e5bd12a6a82d1cd84d72a52f903b97a6f4a50c397dce59fc9efa06afb7")
SITES = {("17A", "cast.legacy"), ("17A", "portal.legacy"), ("17B", "main.legacy"),
         ("pre", "crop.legacy"), ("pre", "portal.crop.legacy"),
         ("17D", "map"), ("17D", "photo_panels"), ("17D", "ui")}


def _programs(manifest):
    """Price a one-for-one replacement of whole shared programs.

    The new keys are distinct symbolic labels for coverage and size checks
    only. Never transfer a creation receipt or first-use capture to a new key.
    """
    boot = grid.floor.boot
    base = boot.audit(manifest)
    keys, spawn, roles, vx = boot._cook(manifest)
    changed = {(n, site): raw for (n, site), (raw, _) in roles.items() if site in SITES}
    if len(changed) != 16 or set(changed) != {(n, site) for n in (1, 4) for site in SITES}:
        raise ValueError("missing reader")
    mapped = {k: k + (b":strips-v1" if site[0] == "17D" else b":GVP1")
              for (_, site), k in changed.items()}
    # A shader revision affects all sites sharing its program, including
    # unchanged branches. Retaining any old descriptor would add a key.
    revised = {mapped.get(k, k) for k in keys}
    touches = sum(raw in mapped for raw, _ in roles.values())
    if ((len(keys), len(mapped), len(revised), len(set(mapped) & spawn),
         len(set(mapped) & vx), touches) != (45, 5, 45, 4, 4, 65)
            or len(revised | keys) != 50):
        raise ValueError("unpriced program change")
    return dict(keys=len(revised), coexisting=len(keys | revised), changed=len(mapped),
                sites_to_repeat=touches, direct_sites=len(changed),
                wave_zero_changed=len(set(mapped) & spawn), vx_changed=len(set(mapped) & vx),
                original_sites=base["sites"], shipping_modules_checked=False)


def _screen(trace, dense):
    """Check the new source and last-use restrictions on the separate UI date."""
    if type(dense) is not bool:
        raise ValueError("expected a known strip fixture")
    at = lead.LEAD+s.UI.frame
    row = trace.displays[at].asset
    if (row is None or row.frame != at or row.ui != strips.SIZE or row.mapping != row.ui
            or row.decoded != row.ui or row.count or row.mesh or row.piece is not None
            or row.ready != 2_403_551 or row.submitted != 2_425_000
            or row.fence != lead.LIVE+s.UI.last_reader or row.remapped != 2_432_400):
        raise BufferError("wrong screen writer, aperture or release")
    if strips.trial is _STRIPS_TRIAL_ORIG and strips.SCREEN_HASH == _STRIPS_SCREEN_HASH_ORIG:
        original, packed, masks, used = _strips_trial_cached(dense)
    else:
        original, packed, masks, used = strips.trial(dense=dense)
    expected = strips.DENSE_HASH if dense else strips.SCREEN_HASH
    if (type(used) is not int or used != (strips.STREAM if dense else 96240)
            or sha256(original).hexdigest() != CONTROLS[dense]
            or sha256(packed).hexdigest() != expected or expected == ring.SCREEN_HASH):
        raise ValueError("wrong screen binding")
    strips.validate(original, packed, masks)
    # Preserve the full four-MiB staged capacity and copy rehearsal.
    slab = bytearray(m.STAGE)
    with memoryview(slab)[:row.mapping] as mapped:
        mapped[:] = packed
    if sha256(memoryview(slab)[:row.mapping]).hexdigest() != expected:
        raise ValueError("screen copy changed")
    return dict(display=at, live_display=s.UI.frame, start=0, end=row.ui, source=expected,
                dictionary=used, remaining=strips.STREAM-used, atlas=strips.IMAGE)


def transition(*, floor_banks=1, extra=0, pressure=m.r.ml.GUARD):
    """A separate, unissued 105-display contract. Not a runtime fallback."""
    if (type(floor_banks) is not int or not 1 <= floor_banks <= 3
            or any(type(n) is not int or not 0 <= n < 2**64 for n in (extra, pressure))):
        raise ValueError("invalid transition charge")
    base, trace, stat, raw = _transition_base()
    if (raw.get("raw") != base.raw or raw.get("mesh") != m.GRID_BYTES
            or raw.get("stream") != base.stream or raw.get("screen") != base.screen):
        raise ValueError("unmatched control")
    screens = [_screen(trace, dense) for dense in (False, True)]
    programs = _programs(grid.floor.boot.example())
    # The original book pays for an extra 512-byte choice record. Require it
    # from the outset, including both screen identities, ABI and approval.
    records = 80*128 + 16*256 + 6*256 + len(trace.displays)*128 + 256 + 512
    if records > lead.BOOK:
        raise BufferError("unfunded screen or program metadata")
    costs = grid.quote(floor_banks=floor_banks, releases=trace.old,
                       extra=extra+lead.BOOK, pressure=pressure)
    if costs["source_credit"] or costs["old_at_end"] != 80 or any(costs["released"]):
        raise BufferError("transition cannot use an early retirement")
    return dict(qualification="unverified", programs=programs, screens=screens, book=lead.BOOK,
                used=records, controls=deepcopy(raw), required_prior_displays=lead.LEAD, banks=floor_banks,
                loading=costs["loading"], timeline=deepcopy(stat),
                screen_slack=s.LIMIT-stat["screen"], live_slack=s.LIMIT-stat["live_peak"],
                extra_source_read=stat["screen"]+strips.SIZE,
                extra_breaks=stat["extra_breaks"],
                extra_mesh_read=max(x.charged+base.other[x.frame]+x.asset.count*grid.g.SLOT
                                    for x in trace.displays[lead.LEAD:lead.LEAD+9]))

if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--floor-banks", type=int, choices=range(4), default=1)
    parser.add_argument("--gather-us", type=int, default=0)
    parser.add_argument("--extra", type=int, default=0)
    parser.add_argument("--pressure", type=int, default=m.r.ml.GUARD)
    parser.add_argument("--transition", action="store_true",
                        help="check the unissued 48-display lead and a separately cooked screen")
    options = vars(parser.parse_args())
    lead_time = options.pop("transition")
    if lead_time and options.pop("gather_us"):
        parser.error("the earlier raw control does not use a sidecar gather")
    try:
        print(json.dumps((transition if lead_time else report)(**options), sort_keys=True, indent=2))
    except (BufferError, ValueError) as exc:
        parser.error(str(exc))
