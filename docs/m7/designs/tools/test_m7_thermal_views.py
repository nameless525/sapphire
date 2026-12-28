"""ML view sharing trial. Run python3 -ISB designs/tools/test_m7_thermal_views.py.

D12, D17, D28 BS3 and D39. Each boot starts from the full compact route,
including RF1 capture + pack, procedural water lists and both VX projections.
These are hypotheses about immutable programs. A successful synthetic replay
does not certify shader semantics, launch times, allocations or a live switch.
"""
from dataclasses import dataclass, replace
from math import isfinite
from pathlib import Path
import sys
import unittest

if __package__:
    from . import test_m7_thermal_fixed as fixed
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_thermal_fixed as fixed


APERTURE = ("17B", "portal_read")
HAIR = ("17B", "main.masked_hair")
FRINGES = (("17B", "main.fringe"), ("17B", "main.tied_fringe"))
AA = (("17D", "edges"), ("17D", "weights"), ("17D", "neighborhood"))


def programs(samples, *, aperture=False):
    """Give each 1x domain one view-independent entry pair on both boots.

    Always bind the same view block. Select the half-space test UNIFORMLY
    per draw, with no override, feature or shader change. Preserve the clip
    position, interpolation, derivatives and material path. Intersect the
    emitted coverage with the portal test at the single exit, including
    frag_depth writers. Use the identical test for destination P03 and crop.
    Each view retains its own origin, projection, viewport and scissor.
    """
    rows = fixed.programs(samples, compact=True)
    if type(aperture) is not bool:
        raise ValueError("unknown aperture recipe")
    for site, key in rows.items():
        view, _, name = key.recipe.partition(".")
        if view not in ("main", "portal"):
            continue
        if site in fixed.FIELD_SITES:
            name = "field_cutout"
            key = replace(key, mask="explicit" + str(key.samples))
        if key.samples == 1:
            view = "shared1"
            key = replace(key, mask="explicit1")
        if aperture and name == "field_cutout":
            name += "_aperture"
        rows[site] = replace(key, recipe=view + "." + name)
    if aperture:
        # Main only. Feed the original aperture triangles through the raw
        # list reader, emit full coverage and preserve RGBA + entry depth.
        # G3 @2 alternates a single 2D impostor view and completed RGBA16F
        # M0. Keep the same sample type, sampler and layout. Clamp mip-zero
        # taps to the tile's texel centers. No output atlas bound in 17A.
        # Prove draw80 selector and UV bounds fit, plus upload and filtering.
        old, candidate = rows[APERTURE], rows["17B", "main.trees"]
        if not fixed.identical(replace(old, recipe=candidate.recipe, mask=candidate.mask), candidate):
            raise ValueError("incompatible aperture state")
        rows[APERTURE] = candidate
    return rows


def census(*, aperture=False):
    fixed4, smaa = (set(programs(n, aperture=aperture).values()) for n in (4, 1))
    return len(fixed4), len(smaa), len(fixed4 & smaa), len(fixed4 | smaa)


def planes(samples):
    """Minimum separate page-backed planes per live 1280x590 generation.

    Add actual row padding, device alignment, AA lookup tables and all
    non-main backing. Never alias a live reconstruction input or infer
    savings from the size of a key set.
    """
    if type(samples) is not int or samples not in (1, 4):
        raise ValueError("unsupported boot")
    sizes = {"color": 8*samples, "depth": 4*samples}
    if samples == 4:
        sizes.update(resolve=8)
    else:
        sizes.update(edges=2, weights=4, neighborhood=8)
    return {role: fixed.h.ml.pages(1280*590*bpp)*fixed.PAGE for role, bpp in sizes.items()}


def check_atlas(event):
    # One sample in a 640x295 tile atlas, ordered resource-use serials
    # across the full generation. Cover edges, corners and multiple tiles.
    if type(event) is not tuple or len(event) != 5:
        raise ValueError("missing aperture sample")
    atlas, inactive, lifetime, tile, tap = event
    if (not blob(atlas) or not blob(inactive) or atlas == inactive
            or type(lifetime) is not tuple or len(lifetime) != 3
            or any(type(i) is not int for i in lifetime)
            or not 0 <= lifetime[0] < lifetime[1] < lifetime[2]
            or type(tile) is not tuple or len(tile) != 4
            or any(type(i) is not int for i in tile)
            or type(tap) is not tuple or len(tap) != 3
            or any(type(i) is not float or not isfinite(i) for i in tap)):
        raise ValueError("atlas feedback, bad lifetime or bad tap")
    x, y, w, h = tile
    u, v, lod = tap
    if (not 0 <= x < x+w <= 640 or not 0 <= y < y+h <= 295 or lod != 0
            or not x+.5 <= u <= x+w-.5 or not y+.5 <= v <= y+h-.5):
        raise ValueError("unclamped atlas sample")


def check_generation(tiles, events):
    """Reconcile a single completed M0 generation with the BS3 capture list.

    Each sampled aperture in this control has its own tile. Capture records
    come from the independent visibility list, in descending projected area
    and stable ID order. All taps share the same completion and reuse cuts.
    """
    if type(tiles) is not tuple or not tiles or type(events) is not tuple or not events:
        raise ValueError("missing portal inventory")
    owners = {}
    prior = None
    for row in tiles:
        if type(row) is not tuple or len(row) != 3:
            raise ValueError("bad capture")
        area, owner, tile = row
        if (type(area) is not int or area <= 0 or type(owner) is not int or owner < 0
                or owner in owners or prior is not None and (-area, owner) <= prior
                or type(tile) is not tuple or len(tile) != 4
                or any(type(i) is not int for i in tile)):
            raise ValueError("invalid capture order or owner")
        x, y, w, h = tile
        if any(x < a+c and a < x+w and y < b+d and b < y+h
               for a, b, c, d in owners.values()):
            raise ValueError("overlapping portal tiles")
        owners[owner] = tile
        prior = (-area, owner)
    pending = set(owners.values())
    generation = previous = None
    for event in events:
        check_atlas(event)
        atlas, _, (done, read, reuse), tile, _ = event
        cuts = (atlas, done, reuse)
        if (generation is not None and generation != cuts
                or previous is not None and read < previous or tile not in owners.values()):
            raise ValueError("crossed M0 lease, reordered read or foreign tile")
        generation, previous = cuts, read
        pending.discard(tile)
    if pending:
        raise ValueError("missing portal read")


def coverage(destination, distance, raster, emitted):
    """Single-sample signed distance after projection, tie belongs inside."""
    if (type(destination) is not bool or type(distance) is not float or not isfinite(distance)
            or any(type(m) is not int or m not in (0, 1) for m in (raster, emitted))):
        raise ValueError("bad view or coverage")
    return raster & emitted if not destination or distance >= 0 else 0


def controls(destination):
    # All masked/opaque cases, both signed zeros, one f32 ULP either side
    # of the plane at unit scale. Also compare the production trace below.
    return tuple(coverage(destination, d, r, e)
                 for d in (-1.0, -2.**-23, -0., 0., 2.**-23, 1.0)
                 for r in (0, 1) for e in (0, 1))


def spawn_floor(samples):
    # Minimum first-scene dependencies of THIS trial. Actual signed spawn
    # set must include every further dependency even if another role aliases it.
    base = {("compute", "skin"), ("pre", "P03"), ("17B", "main.hero"),
            ("17B", "main.near"), ("17D", "grid"), ("17D", "threshold"),
            ("17D", "up"), ("17D", "grade"), ("17D", "ui")}
    return frozenset(base.union(AA if samples == 1 else ()))


@dataclass(frozen=True)
class Device:
    adapter: bytes
    driver: bytes
    build: bytes
    samples: int
    aperture: bool


@dataclass(frozen=True)
class Boot:
    device: Device
    # Trusted, independently enumerated cook descriptors per draw site.
    rows: dict
    blobs: dict
    spawn: frozenset
    modules: dict             # descriptor -> all required module byte IDs
    segment1: frozenset       # module IDs physically present at Wave 0
    module_bytes: int         # complete padded segment payloads
    seed_bytes: int
    builds: tuple             # ordered (canonical bytes, wave), incl. rebuilds
    extras: tuple             # unique additional descriptors, all due early
    # Reference and observed ordered traces per original role, with every
    # clipped primitive, derivative, depth, mask, sample RGBA, draw order,
    # resource epoch, binding and transition. Use independent signed captures
    # from this device. A 1x trial compares against 1x masked + full SMAA.
    reference: dict
    observed: dict
    clips: dict
    field: dict
    tiles: tuple              # independent visible capture list
    atlas: tuple
    capabilities: frozenset
    vx_cold: frozenset
    vx_us: int
    launch_us: tuple          # (p95, upper CI) per warm R1 regime


UI_XZ_CAPS = frozenset({"ui:VERTEX_STORAGE:read:53664", "ui:uniform:10304+2048",
                        "ui:r8unorm:D3:1024+filter+COPY_DST+TEXTURE_BINDING"})


def capabilities(samples):
    required = {"rgba16f:blend+filter+render1", "depth32:render1", "explicit1",
                "depth16:render1", "r32uint:render1", "rgba32uint:render1"}
    return UI_XZ_CAPS | frozenset(required.union(
        {"rgba16f:blend+resolve4", "depth32:render4", "explicit4"}
        if samples == 4 else {"rg8+rgba8:render+filter1"}))


def trace_sites(rows, samples):
    # The two 4x fringe workloads must remain independently witnessed at
    # 1x even though both issue the single deterministic masked-hair recipe.
    return set(rows).union(FRINGES if samples == 1 else ())


def clip_sites(rows):
    return {site: controls(site[1].startswith("portal.")) for site, key in rows.items()
            if site[0] == "pre" or key.recipe.startswith("shared1.")}


def blob(x):
    return type(x) is bytes and bool(x)


def audit(device, boot):
    """Validate one boot against an independently selected device profile."""
    if (type(device) is not Device or type(boot) is not Boot or type(boot.device) is not Device
            or not all(blob(v) for v in (device.adapter, device.driver, device.build))
            or any(not fixed.identical(getattr(boot.device, k), getattr(device, k))
                   for k in Device.__dataclass_fields__)):
        raise ValueError("wrong device, profile or build")
    n = device.samples
    rows = programs(n, aperture=device.aperture)
    if (type(boot.capabilities) is not frozenset or not capabilities(n) <= boot.capabilities
            or type(boot.rows) is not dict or boot.rows.keys() != rows.keys()
            or any(not fixed.identical(boot.rows[k], p) for k, p in rows.items())
            or type(boot.blobs) is not dict or boot.blobs.keys() != rows.keys()
            or type(boot.extras) is not tuple or not all(map(blob, boot.extras))):
        raise ValueError("incomplete recipe or unsupported device")
    classes = {}
    for site, key in rows.items():
        raw = boot.blobs[site]
        if not blob(raw) or classes.setdefault(key, raw) != raw:
            raise ValueError("different shipping descriptor")
    planned = set(classes.values()).union(boot.extras)
    if len(planned) != len(classes) + len(boot.extras) or len(planned) > fixed.thermal.CAP:
        raise ValueError("unexpected alias or exhausted reserve")

    sites = trace_sites(rows, n)
    if (any(type(t) is not dict or t.keys() != sites or not all(map(blob, t.values()))
            for t in (boot.reference, boot.observed)) or boot.reference != boot.observed
            or type(boot.clips) is not dict or boot.clips.keys() != clip_sites(rows).keys()
            or any(not fixed.identical(boot.clips[s], c) for s, c in clip_sites(rows).items())):
        raise ValueError("missing workload, clip or parity failure")
    fields = set(fixed.FIELD_SITES).union({APERTURE} if device.aperture else ())
    if type(boot.field) is not dict or boot.field.keys() != fields:
        raise ValueError("missing paired field evidence")
    shaders, reflected = {}, {}
    for s in fixed.FIELD_SITES:
        proof = boot.field[s]
        fixed.verify_field(s, rows[s], proof, shaders, reflected)
        if proof.descriptor != boot.blobs[s] or proof.observed != boot.observed[s]:
            raise ValueError("foreign field evidence")
    check_generation(boot.tiles, boot.atlas)
    if device.aperture:
        # Same G2, G3 and both reflected stages as main.trees. Only the
        # aperture branch must emit full coverage for every raster mask.
        full = (1 << n)-1
        p = boot.field["17B", "main.trees"]
        a = boot.field[APERTURE]
        if (type(a) is not fixed.FieldProof or not blob(a.observed)
                or not blob(a.reference) or a.observed != a.reference
                or a.observed != boot.observed[APERTURE]
                or any(not fixed.identical(getattr(a, k), getattr(p, k))
                       for k in ("descriptor", "g2", "g3", "vertex", "fragment"))
                or not fixed.identical(a.masks, tuple((r, r, full) for r in range(full+1)))):
            raise ValueError("aperture coverage, descriptor or layout changed")

    if (type(boot.spawn) is not frozenset or not spawn_floor(n) <= boot.spawn <= rows.keys()
            or type(boot.module_bytes) is not int or not 0 < boot.module_bytes <= 128*1024
            or type(boot.seed_bytes) is not int or not 0 <= boot.seed_bytes <= 384*1024
            or type(boot.modules) is not dict or boot.modules.keys() != planned
            or type(boot.segment1) is not frozenset or not all(map(blob, boot.segment1))
            or any(type(m) is not frozenset or not m or not all(map(blob, m))
                   for m in boot.modules.values()) or type(boot.builds) is not tuple):
        raise ValueError("bad spawn, segment or dependency set")
    early = {boot.blobs[s] for s in boot.spawn}.union(boot.extras)
    seen = set()
    prior = 0
    for event in boot.builds:
        if type(event) is not tuple or len(event) != 2:
            raise ValueError("invalid build receipt")
        raw, wave = event
        if (not blob(raw) or raw not in planned or type(wave) is not int
                or not prior <= wave <= 1):
            raise ValueError("unexpected or late creation")
        if wave == 0:
            if not boot.modules[raw] <= boot.segment1:
                raise ValueError("missing Wave 0 shader module")
            early.discard(raw)
        seen.add(raw)
        prior = wave
    if seen != planned or early:
        raise ValueError("incomplete warmup")
    if (type(boot.vx_cold) is not frozenset
            or not fixed.vx_subset(boot.blobs) <= boot.vx_cold <= planned
            or type(boot.vx_us) is not int or not 0 < boot.vx_us <= 150000
            or type(boot.launch_us) is not tuple or len(boot.launch_us) != 3):
        raise ValueError("missing or slow cold VX subset or launch evidence")
    for pair, ceiling in zip(boot.launch_us, (168000, 326800, 428500)):
        if (type(pair) is not tuple or len(pair) != 2 or any(type(t) is not int for t in pair)
                or not 0 < pair[0] <= pair[1] <= ceiling):
            raise ValueError("warm launch budget")
    return len(seen), len(boot.builds)


def overlap(device4, fixed_boot, smaa_boot):
    """Offline byte reconciliation only. Separate launches supply neither
    one joint spawn graph nor the memory and timing proof of a live boot.
    """
    audit(device4, fixed_boot)
    if device4.samples != 4:
        raise ValueError("expected the fixed 4x control")
    audit(replace(device4, samples=1), smaa_boot)
    forward, reverse, dependencies = {}, {}, {}
    for boot in (fixed_boot, smaa_boot):
        for site, program in boot.rows.items():
            raw = boot.blobs[site]
            if (forward.setdefault(program, raw) != raw
                    or reverse.setdefault(raw, program) != program
                    or dependencies.setdefault(raw, boot.modules[raw]) != boot.modules[raw]):
                raise ValueError("different immutable bytes, module IDs or accidental alias")
    # Without a common descriptor map for extras, do not count them as
    # shared. A duplicate must first be reconciled as a named recipe.
    extras = fixed_boot.extras + smaa_boot.extras
    if len(set(reverse).union(extras)) != len(reverse)+len(extras):
        raise ValueError("unreconciled optional descriptor")
    return len(reverse)+len(extras)


def synthetic(n, aperture=False, extras=()):
    """Fabricated positive control. No actual device observations."""
    device = Device(b"adapter", b"driver", b"build", n, aperture)
    rows = programs(n, aperture=aperture)
    raw = {s: repr(p).encode() for s, p in rows.items()}
    spawn = spawn_floor(n).union({("17A", "portal.eye"), APERTURE})
    w0 = {raw[s] for s in spawn}.union(extras)
    w1 = set(raw.values())-w0
    modules = {k: frozenset({b"shader:" + k}) for k in w0 | w1}
    builds = tuple((k, i) for i, keys in enumerate((w0, w1)) for k in sorted(keys))
    traces = {s: repr(s).encode() for s in trace_sites(rows, n)}
    proofs = {}
    for s in set(fixed.FIELD_SITES).union({APERTURE} if aperture else ()):
        full = (1 << rows[s].samples)-1
        masks = tuple((r, r & m, m) for r in range(full+1) for m in range(full+1)
                      if s != APERTURE or m == full)
        proofs[s] = fixed.FieldProof(traces[s], traces[s], raw[s], fixed.FIELD_G2, fixed.FIELD_G3,
                                     (4, 10, 8, 4, 0), (4, 9, 16, 8, 0), masks)
    atlas = ((b"M0", b"neutral", (5, 6, 7), (0, 0, 320, 295), (319.5, 294.5, 0.)),
             (b"M0", b"neutral", (5, 6, 7), (320, 0, 320, 295), (320.5, .5, 0.)))
    tiles = ((94000, 3, (0, 0, 320, 295)), (94000, 7, (320, 0, 320, 295)))
    return Boot(device, rows, raw, spawn, modules, frozenset.union(*(modules[k] for k in w0)),
                128*1024, 384*1024, builds, extras, traces, traces.copy(), clip_sites(rows),
                proofs, tiles, atlas, capabilities(n), fixed.vx_subset(raw), 150000,
                ((160000, 168000), (320000, 326800), (420000, 428500)))


class ViewTrial(unittest.TestCase):
    def test_inventory(self):
        self.assertEqual(census(), (43, 35, 31, 47))
        self.assertEqual(census(aperture=True), (42, 34, 31, 45))
        for n, total in ((4, 146), (1, 148)):
            old, new = fixed.programs(n, compact=True), programs(n)
            self.assertEqual(old.keys(), new.keys())
            self.assertEqual(len(new), total)
            for s in old:
                self.assertEqual(old[s], replace(new[s], recipe=old[s].recipe, mask=old[s].mask))
            self.assertEqual(new["17A", "probe_capture"].depth, (fixed.D16, "greater", True))
            self.assertEqual(new["17A", "probe_pack"].targets[0][0], "R32Uint")
            self.assertEqual(new["17B", "book"], new["17B", "main.near"])
            for site in ("hero", "near", "grass", "actor_hull", "eye", "ocean", "light.mesh"):
                pair = [p for (_, k), p in new.items() if k in ("main."+site, "portal."+site)]
                self.assertEqual(len(pair), 2)
                self.assertEqual(pair[0] == pair[1], n == 1)
            for profile in ("main", "portal"):
                for role in ("ocean", "inland"):
                    water = next(p for (_, s), p in new.items() if s == profile+"."+role)
                    self.assertEqual(water.depth, (fixed.D32, "greater_equal", False))
                    self.assertEqual(water.targets[0][1], "rgb")

    def test_independent_boot_and_headroom(self):
        for n, keys in ((4, 43), (1, 35)):
            for aperture in (False, True):
                count = keys - int(aperture)
                boot = synthetic(n, aperture)
                self.assertEqual(audit(boot.device, boot), (count, count))
                extra = tuple(str(i).encode() for i in range(45-count))
                full = synthetic(n, aperture, extra)
                self.assertEqual(audit(full.device, full), (45, 45))
                for overflow in (extra+(b"other",), (extra[0],)*2, (boot.builds[0][0],)):
                    self.assertRaises(ValueError, audit, boot.device, synthetic(n, aperture, overflow))

    def test_shared_bytes_and_no_union_reserve(self):
        for aperture, count in ((False, 47), (True, 45)):
            a, b = synthetic(4, aperture), synthetic(1, aperture)
            self.assertEqual(overlap(a.device, a, b), count)
            more = synthetic(1, aperture, (b"new",))
            self.assertGreater(overlap(a.device, a, more), fixed.thermal.CAP)
            # A change can pass one boot in isolation and still break the
            # proposed union. Replace one entire class, including warmup.
            old, new = b.blobs["17A", "probe_pack"], b"other pack"
            def remap(k):
                return new if k == old else k
            split = replace(b, blobs={s: remap(k) for s, k in b.blobs.items()},
                            modules={remap(k): v for k, v in b.modules.items()},
                            builds=tuple((remap(k), w) for k, w in b.builds))
            self.assertEqual(audit(split.device, split), audit(b.device, b))
            self.assertRaises(ValueError, overlap, a.device, a, split)
            self.assertRaises(ValueError, overlap, a.device, a, synthetic(1, not aperture))
            other = replace(b, modules={**b.modules, old: frozenset({b"changed"})})
            self.assertEqual(audit(other.device, other), audit(b.device, b))
            self.assertRaises(ValueError, overlap, a.device, a, other)

    def test_wave_0_and_seal(self):
        for n in (4, 1):
            b = synthetic(n)
            key = b.blobs[AA[0] if n == 1 else APERTURE]
            late = tuple(e for e in b.builds if e[0] != key) + ((key, 1),)
            for patch in (dict(spawn=frozenset()), dict(spawn=b.spawn-{("17D", "grade")}),
                          dict(builds=late), dict(builds=b.builds[:-1]),
                          dict(builds=b.builds+((key, 0),)), dict(builds=b.builds+((key, 2),)),
                          dict(builds=b.builds+((key, True),)),
                          dict(segment1=b.segment1-b.modules[key]),
                          dict(module_bytes=b.module_bytes+1), dict(seed_bytes=b.seed_bytes+1),
                          dict(vx_us=150001), dict(vx_cold=frozenset()),
                          dict(launch_us=((168000, 168001),)+b.launch_us[1:])):
                self.assertRaises(ValueError, audit, b.device, replace(b, **patch))
            duplicate = replace(b, builds=b.builds+(b.builds[-1],))
            self.assertEqual(audit(b.device, duplicate), (len(b.builds), len(b.builds)+1))

    def test_device_descriptor_and_rendering_failures(self):
        for n in (4, 1):
            b = synthetic(n, True)
            key = ("17A", "portal.hero")
            changed = replace(b.rows[key], samples=True)
            proof = b.field[APERTURE]
            for patch in (dict(device=replace(b.device, samples=5-n)),
                          dict(device=replace(b.device, driver=b"stale")),
                          dict(device=replace(b.device, samples=float(n))),
                          dict(capabilities=frozenset()), dict(rows={**b.rows, key: changed}),
                          dict(blobs={**b.blobs, key: b"specialized shader"}),
                          dict(clips={**b.clips, key: controls(False)}),
                          dict(observed={**b.observed, FRINGES[1]: b"skipped"}),
                          dict(field={**b.field, APERTURE: replace(proof, masks=())}),
                          dict(field={**b.field, APERTURE: replace(proof, g3=proof.g3+("M0",))}),
                          dict(atlas=())):
                self.assertRaises(ValueError, audit, b.device, replace(b, **patch))

    def test_half_space(self):
        self.assertEqual(sum(controls(False)), 6)
        self.assertEqual(sum(controls(True)), 4)
        for d in (float("nan"), float("inf"), -float("inf"), True):
            self.assertRaises(ValueError, coverage, True, d, 1, 1)
        for r in (True, 1., 2, -1):
            self.assertRaises(ValueError, coverage, False, 1., r, 1)

    def test_aperture_clamp_and_retirement(self):
        event = synthetic(4).atlas[0]
        for i, value in ((1, b"M0"), (2, (5, 5, 7)), (2, (5, 6, 6)),
                         (3, (0, 0, 641, 295)), (4, (320., 1., 0.)),
                         (4, (319., 1., 1.)), (4, (float("nan"), 1., 0.))):
            self.assertRaises(ValueError, check_atlas, event[:i]+(value,)+event[i+1:])

    def test_crossed_generation_and_tile_ownership(self):
        b = synthetic(4, True)
        a, z = b.atlas
        later = z[:2]+((5, 7, 8),)+z[3:]
        foreign = (b"M1",)+z[1:]
        conflict = z[:3]+((319, 0, 321, 295), z[4])
        for event in (later, foreign, conflict):
            check_atlas(event)
        check_generation(b.tiles, (a, a, z))
        for patch in (dict(atlas=(a, later)), dict(atlas=(a, foreign)),
                      dict(atlas=(a, a)), dict(tiles=b.tiles[::-1]),
                      dict(tiles=b.tiles[:1]), dict(tiles=(b.tiles[0], (1, 3, z[3]))),
                      dict(atlas=(a, conflict), tiles=(b.tiles[0], (1, 7, conflict[3])))):
            self.assertRaises(ValueError, audit, b.device, replace(b, **patch))

    def test_main_plane_floor(self):
        self.assertEqual(sum(planes(4).values()), 42303488)
        self.assertEqual(sum(planes(1).values()), 19677184)
        self.assertEqual(sum(planes(1)[s] for _, s in AA), 10600448)
        self.assertRaises(ValueError, programs, True)
        self.assertRaises(ValueError, programs, 4.)


if __name__ == "__main__":
    unittest.main()
