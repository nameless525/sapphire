"""Fixed ML boot experiment. Run with python3 -ISB designs/tools/test_m7_thermal_fixed.py.

D17 §§2–5 and D43 §§2, 5–6. These are proposed shader programs and
adversarial controls, not compiled modules, phone timings or a release seal.
Enumerate both views, every blocker class and both RGB/share projections.
Use full-rate ordered effects even on frames without portals. Leave every
VX-1 allocation charged. No new quality, resolution or cadence concession.
"""
from collections import Counter
from dataclasses import dataclass, replace
from math import isfinite
from pathlib import Path
from struct import iter_unpack, pack, unpack, unpack_from
import sys
import unittest

if __package__:
    from . import m7_headroom as h, m7_thermal as s98, test_m7_thermal_keys as thermal
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_headroom as h
    import m7_thermal as s98
    import test_m7_thermal_keys as thermal


RGBA = "RGBA16Float"
D32 = thermal.D32
D16 = "Depth16Unorm"
# (RGB source, destination), (alpha source, destination). Add throughout.
OVER = (("one", "1-srcA"), ("one", "1-srcA"))
RGB = (("one", "1-srcA"), ("zero", "one"))
STRAIGHT = (("srcA", "1-srcA"), ("zero", "one"))
MASK = (("zero", "one"), ("one", "1-srcA"))
PAGE = h.ml.PAGE
SLOTS = 3600 * 30
# Minimum first-scene dependencies of the fixed profile. Additional spawn
# dependencies must come from the independent cook and first-use audit.
SPAWN_FLOOR = frozenset({("compute", "skin"), ("pre", "P03"), ("17B", "main.hero"),
                         ("17B", "main.near"), ("17D", "grid"), ("17D", "threshold"),
                         ("17D", "up"), ("17D", "grade"), ("17D", "ui")})


@dataclass(frozen=True)
class Program:
    # A recipe fixes one module, entry pair and explicit resource layout.
    # Shipping must substitute canonical bytes at EVERY actual call site.
    recipe: str
    samples: int
    targets: tuple
    depth: tuple
    primitive: str
    buffers: tuple
    mask: str


def programs(samples=4, *, compact=False):
    """Proposed closed role map. Keys are (bucket, draw site), never counts.

    One pipeline per recipe and immutable state. Each listed site must
    rebind the same layout (including neutral inputs) and use the same
    shader entry. Fail the trial on a split unless independently repriced.
    """
    if type(samples) is not int or samples not in (1, 4) or type(compact) is not bool:
        raise ValueError("choose one boot configuration")
    rows = {}

    def add(bucket, recipe, sites, n=1, targets=(RGBA,), depth=(D32, "greater", True),
            primitive="list/back", buffers=(), mask="all", blend=None, writes="rgba"):
        key = Program(recipe, n, tuple((fmt, writes, blend) for fmt in targets),
                      depth, primitive, buffers, mask)
        for site in sites.split():
            if (bucket, site) in rows:
                raise ValueError("duplicate site")
            rows[bucket, site] = key

    add("compute", "L6", "skin", 0, (), (), "compute")
    add("17A", "A03", "seed clear", targets=(), depth=(D16, "always", True))
    if compact:
        # D14 snow trial. Always issue the full 256-square 3-MRT tuple.
        # Recompute both mappings over the union of dirty pixels, including
        # wrapped pages. Require exact preserved values and no read feedback.
        add("17A", "WL8+HI8", "interaction snow",
            targets=("RGBA8Unorm", "R16Float", "R8Unorm"), depth=())
    else:
        add("17A", "WL8", "interaction", targets=("RGBA8Unorm", "R16Float"), depth=())
        add("17A", "HI8", "snow", targets=("R8Unorm",), depth=(), writes="r")

    # D39 RF1 nonrecursive analytic input. One fixed 1x RGBA16F+D16
    # indoor capture using a common pulled triangle-list domain. Any
    # additional capture program (e.g. a mandatory strip) breaks this trial.
    # Pack six mips from the completed logical face, one R32Uint descriptor.
    add("17A", "RF1.capture", "probe_capture", depth=(D16, "greater", True),
        primitive="list/none")
    add("17A", "RF1.pack", "probe_pack", targets=("R32Uint",), depth=(), writes="r")

    # D15 BI4 L0 has a normal plane. The other levels omit it. Recompute
    # dirty mips through the same level shader, no implicit generate step.
    add("17A", "BI4.near", "bake0", targets=("RGBA8Unorm", "RG8Unorm"), depth=())
    add("17A", "BI4.far", "bake1 bake2", targets=("RGBA8Unorm",), depth=())

    # D14 WL4 near/far pulled from one u32 stream, u16 strip restart only.
    # D4, WL1 and eligible legacy lists share a G2 u32 reader and BMT
    # vertex texture. The draw selects a three-plane 8+8+8 B decoder for
    # legacy vertices, using the SAME pull binding as the rig stream. Admit
    # only legacy materials expressible with the same four-map layout,
    # lighting, output, winding and depth. Otherwise pay for each split.
    # BI4 keeps its per-instance patch. BI3 uses one two-sided program with
    # weather, wind, masks, hanging weights, tier substitutions and trails.
    # P03 and C6 use one producer per domain with draw-uniform output coding
    # and crop transform. No producer reads the eye array. The common receiver
    # budget still requires <=4 storage bindings/stage and <=9 ML hero views.
    domains = (
        ("world", "near far clutter", "strip/u16/back", ()),
        ("actor", "hero bmt swarm legacy", "list/back", ()),
        ("patch", "terrain", "list/back", ("instance:Uint32x4",)),
        ("field", "trees leaves grass", "list/none", ()),
    )
    for domain, sites, topology, vb in domains:
        add("17A", "shadow." + domain, " ".join("cast." + s for s in sites.split()),
            targets=(), depth=(D16, "greater", True), primitive=topology, buffers=vb)
        # Charge potential static and masked blockers even if absent in a test scene.
        add("pre", "visibility." + domain,
            " ".join("crop." + s for s in sites.split()) +
            (" crop.impostor crop.vx_cutout" if domain == "field" else "") +
            (" P03 arms.depth" if domain == "actor" else ""),
            targets=("R32Uint",), primitive=topology, buffers=vb, writes="r")

    # Capture P03 and C6 in the destination view before each portal
    # color pass. Exit clipping, projection, eye origin and crop metadata
    # are draw data, no producer binds its output. Use identical physical
    # scratch only with ordered final reads and complete clears before each
    # new view, then rebuild main visibility. Count any additional backing.
    rows["pre", "crop.aperture"] = rows["pre", "crop.vx_cutout"]
    for (bucket, site), key in tuple(rows.items()):
        if bucket == "pre" and site not in ("arms.depth", "crop.aperture"):
            rows["pre", "portal." + site] = key

    for view, n in (("portal", 1), ("main", samples)):
        # Different view shaders even on a 1x boot. Portal half-space clipping
        # is live in every destination program. Do not bind its writable atlas.
        def draw(bucket, name, sites, **kw):
            add("17A" if view == "portal" else bucket, view+"."+name,
                " ".join(view+"."+s for s in sites.split()), n, **kw)

        for domain, sites, topology, vb in domains:
            if domain == "actor":
                sites += " grime" + (" arms" if view == "main" else "")
                if n == 1:
                    sites += " masked_hair"
            fused = compact and n == 4 and domain == "actor"
            if fused:
                # Always emit an explicit mask (0xf on opaque). Keep the
                # strict depth test and original draw order across hulls.
                sites += " fringe tied_fringe"
            draw("17B", domain, sites, primitive=topology, buffers=vb,
                 mask="explicit4" if fused or (n == 4 and domain == "field") else "all")
        if n == 4 and not compact:
            # D12 strict fallback for every fringe. No hardware A2C, no
            # separate Equal key. Independent four-bit coverage and world A.
            draw("17B", "strict", "fringe tied_fringe", mask="explicit4")
        # D17 VX4b isolated dissolve batches, one discard-free module.
        # Emit full coverage on ordinary hulls, matched dissolve mask
        # otherwise. A different shader or LRZ failure breaks this trial.
        draw("17B", "hull", "actor_hull bmt_hull dissolve_hull", primitive="list/front",
             depth=(D32, "greater", False), mask="explicit" + str(n))
        draw("17B", "sky", "sky", depth=(D32, "greater_equal", False))
        # D38 CR2 reins are among the vx_cutout draws. An independent
        # ribbon layout, topology or coverage mode costs another key.
        draw("17B", "cutout", "impostor vx_cutout", primitive="list/none")
        # D39 ordered water. Even a fully opaque underside preserves the
        # depth and world share. Keep separate ordered draws, selecting
        # face and shader path with draw data and front_facing. One common
        # masked-off alpha equation replaces M6 water's unused REPLACE.
        wet = dict(depth=(D32, "greater_equal", False), blend=RGB, writes="rgb")
        if not compact:
            draw("17C", "ocean_strip", "ocean", primitive="strip/u16/none", **wet)
        # Pre-resolve precipitation only. Lower each four-corner strip to
        # six procedural list vertices. Require the same typed shelter view,
        # draw uniforms and neutral bindings as water, with no depth read.
        water = "inland weather" + (" ocean" if compact else "")
        draw("17C", "water", water, primitive="list/none", **wet)
        # D38 CR4 uses the transparent anime surface with L6 output pulled
        # from the common raw stream, Fresnel and analytic sky/GI refraction.
        # Glass must use the same straight-alpha shader, layout and cull.
        draw("17C", "surface", "glass slime", depth=(D32, "greater", False),
             blend=STRAIGHT)
        # C6 reader trial. Both modes explicitly emit frag_depth, ordinary
        # eyes copying raster z and through-hair emitting certified fringe z.
        # Require identical cull, per-sample ownership and precision, reprice
        # late-Z. G2 @3 requires pruning a proven unused view. No ML T02b.
        draw("17C", "C6", "eye through_hair", depth=(D32, "greater_equal", False),
             blend=STRAIGHT)
        # D17 sharp, soft, mesh, ribbon and dome roles require one pulled
        # triangle-list vertex domain, including the original quad fallback.
        # Emit effective RGB opacity b, then independent mask a in its own
        # original projection. No pairing, no inferred transmittance mask.
        for label, blend, writes in (("light", RGB, "rgb"), ("mask", MASK, "a")):
            sites = " ".join(label+"."+s for s in
                             ("sharp", "soft", "mesh", "ribbon", "quad", "dome", "fallback_uber"))
            draw("VX4", label, sites, depth=(D32, "greater_equal", False),
                 primitive="list/none", blend=blend, writes=writes)

    add("17B", "aperture", "portal_read", samples, primitive="list/none")
    # D43 PX1 held book leases C1. Require an actual matching static
    # material descriptor or charge a separate key, even on a cache hit.
    rows["17B", "book"] = rows["17B", "main.near"]
    # Direct D6 head probes. Meter survives even with adaptation disabled.
    add("17D", "meter", "grid reduce flare", targets=("RGBA32Uint",), depth=())
    add("17D", "down", "threshold down", depth=())
    add("17D", "up", "up", depth=(), blend=(("one", "one"), ("zero", "one")))
    screen = ("BGRA8UnormSrgb",)
    add("17D", "display", "grade photo_png", targets=screen, depth=())
    # D19 XZ trial. Four non-indexed corners, no vertex attributes or
    # culling. Vertex storage reads six words at page_base+instance_index.
    add("17D", "UI.pull24.xz", "ui map photo_panels", targets=screen, depth=(),
        primitive="strip/none", buffers=(), blend=OVER)
    # EXR copies linear source strips directly, without a post-grade draw.
    if samples == 1:
        for role, fmt in (("edges", "RG8Unorm"), ("weights", "RGBA8Unorm"),
                          ("neighborhood", RGBA)):
            add("17D", "SMAA." + role, role, targets=(fmt,), depth=())
    return rows


def identical(value, expected):
    """Do not let True, 1.0 or a tuple subclass stand in for an ABI field."""
    if type(value) is not type(expected):
        return False
    if type(expected) is Program:
        return all(identical(getattr(value, f), getattr(expected, f)) for f in Program.__dataclass_fields__)
    if type(expected) is tuple:
        return len(value) == len(expected) and all(identical(a, b) for a, b in zip(value, expected))
    return value == expected


def audit(rows, samples, *, late=0, extra=(), compact=False):
    expected = programs(samples, compact=compact)
    if (type(late) is not int or late or type(rows) is not dict or
            type(extra) is not tuple or any(type(s) is not str or not s for s in extra)
            or rows.keys() != expected.keys()
            or any(not identical(rows[k], v) for k, v in expected.items())):
        raise ValueError("missing, late or changed program")
    # Fresh reservations for unresolved variants, even with repeated names.
    count = len(set(rows.values())) + len(extra)
    if count > thermal.CAP:
        raise ValueError("over ML cap")
    return count


def verify_builds(sites, builds, *, spawn_sites, seed_bytes, module_bytes, compact=False,
                  paired=None, extras=()):
    """Compare independent cook and creation receipts, using full canonical bytes.

    The engine supplies signed, shipping-equivalent inputs. Each site has
    one descriptor including final shaders, entries, layouts, fixed state,
    features and attachments. Multiple variants require separate roles.
    Each creation supplies (bytes, wave), even for a rebuild. Repeated
    builds pay their real boot time but count once against the key cap.
    Byte equality cannot by itself verify shader semantics or trace coverage.
    """
    if type(compact) is not bool or type(extras) is not tuple:
        raise ValueError("missing boot choice")
    if paired is None:
        if extras:
            raise ValueError("no reserved variants")
        proposal = programs(compact=compact)
    else:
        if not compact:
            raise ValueError("pairing requires the compact base")
        proposal = paired_programs()
        paired_audit(proposal, paired, extras=extras)
    if type(sites) is not dict or sites.keys() != proposal.keys():
        raise ValueError("unreconciled draw sites")
    if paired is not None and any(sites[s] != paired[s].descriptor for s in FIELD_SITES):
        raise ValueError("proof belongs to different shader bytes")
    # D20 §4 and Capacity §6.3. Segment 1 holds mandatory Wave-0 modules.
    # Segment 2 is an optional seed. Count padding against its own slot.
    if (type(spawn_sites) is not frozenset or not SPAWN_FLOOR <= spawn_sites <= proposal.keys() or
            type(module_bytes) is not int or not 0 < module_bytes <= 128*1024 or
            type(seed_bytes) is not int or not 0 <= seed_bytes <= 384*1024):
        raise ValueError("invalid spawn set or segment overflow")
    classes = {}
    for site, key in proposal.items():
        blob = sites[site]
        if type(blob) is not bytes or not blob or classes.setdefault(key, blob) != blob:
            raise ValueError("different shipping descriptor in proposed class")
    planned = set(classes.values()).union(extras)
    if len(planned) != len(classes)+len(extras) or len(planned) > thermal.CAP:
        raise ValueError("unexpected merge or overflow")
    # No dependency graph for optional extras here. Require them all early.
    needed = {sites[site] for site in spawn_sites}.union(extras)
    seen = set()
    count = 0
    prior = 0
    for event in builds:
        if type(event) is not tuple or len(event) != 2:
            raise ValueError("invalid creation receipt")
        blob, wave = event
        if (type(wave) is not int or not prior <= wave <= 1 or
                type(blob) is not bytes or blob not in planned):
            raise ValueError("unknown, reordered or post-seal creation")
        if not wave:
            needed.discard(blob)
        seen.add(blob)
        count += 1
        prior = wave
    if seen != planned or needed:
        raise ValueError("incomplete warmup or missing spawn program")
    return len(seen), count


def vx_subset(sites):
    """D17 VX0 cold comparison crosses bucket boundaries.

    Include the dual-purpose crop and character programs that handle
    cutouts or dissolve. Time the complete set, including compilation.
    """
    return frozenset(blob for (_, site), blob in sites.items()
                     if any(tag in site for tag in (".light.", ".mask.", "vx_cutout",
                                                    "dissolve_hull", "hero")))


def breakdown(samples, *, compact=False):
    entries = programs(samples, compact=compact)
    return Counter(bucket for bucket, key in {(b, v) for (b, _), v in entries.items()})


# Additional D15 §§3–4 sensitivity only. No change to either boot manifest,
# VX coverage accounting, attachment backing or pressure(). All five roles
# share a draw-uniform selector, one vertex/fragment pair and one reflected
# layout PER VIEW. Every inactive binding still needs a legal stand-in.
FIELD_SITES = tuple((bucket, view + "." + role)
                    for bucket, view in (("17A", "portal"), ("17B", "main"))
                    for role in ("trees", "leaves", "grass", "impostor", "vx_cutout"))
FIELD_G2 = (
    "raw_geometry", "material224", "wind", "draw80_dynamic", "runs", "plants",
    "trail", "trail_params", "previous_trail", "press", "press_params",
    None, "relative_height", "decal", "snow", "gi_sampler", "gi_view")
# G2 vertex storage 0/1/4/5. Rebind VX geometry, materials and per-draw
# inputs at those same slots. No extra vertex SSBO elsewhere. G2 @1 alone
# joins up to three fragment SSBOs. Slots @11/17/18 stay vacant. M6 G4d writes
# one ground color per edge chunk in the last word of its run @4, so the field
# reads no coarse map, albedo array or terrain uniform. The line 47 layout with
# those bindings is refused below. Preserve WL8/HI7/HI8 @12..14 and GI
# @15/16. No vertex buffers. Fixed G3 slots for color, mask, one-plane
# impostor, effect sheet and ramp. Fragment views total 8 global + 3
# expanded + 5 local, including unused stand-ins.
FIELD_G3 = ("color", "mask", "impostor", "sheet", "ramp")


def paired_programs():
    rows = programs(compact=True)
    for site in FIELD_SITES:
        n = 1 if site[0] == "17A" else 4
        rows[site] = Program(site[1].split(".")[0] + ".field_cutout", n,
                             ((RGBA, "rgba", None),), (D32, "greater", True),
                             "list/none", (), "explicit"+str(n))
    return rows


@dataclass(frozen=True)
class FieldProof:
    # Capture independently on the same workload. A canonical role trace
    # includes every draw in order, clipped vertices, winding, gradients,
    # mip/UV, wind, blade LOD, contact, palette, atlas generation, erosion,
    # coverage, depth and stored RGBA per sample. Include crop boundaries,
    # edge ties and shadow/crop parity. Exercise first grass from either
    # load inventory or field kinds, then a bare load with the edge retained.
    # Missing coverage stays unqualified.
    reference: bytes
    observed: bytes
    descriptor: bytes
    g2: tuple
    g3: tuple
    # Stage totals across every group, including inactive entries, ordered
    # as storage buffers, uniforms, sampled views, samplers, storage images.
    vertex: tuple
    fragment: tuple
    # (raster mask, original surviving samples, emitted mask), all cases.
    masks: tuple


def verify_field(site, program, proof, classes, reflected):
    """Validate one field receipt against its view's accumulated class and layout."""
    p = proof
    if (type(p) is not FieldProof or not identical(p.g2, FIELD_G2) or
            not identical(p.g3, FIELD_G3) or
            any(type(x) is not bytes or not x for x in (p.reference, p.observed, p.descriptor))
            or p.reference != p.observed or
            classes.get(program, p.descriptor) != p.descriptor):
        raise ValueError(f"different role trace, layout or immutable program at {site}")
    # D15 field. Vertex storage G2 @0/1/4/5, uniforms G0 @0/11 + G1 @0
    # + G2 @2/3/7/10, views G2 @6/8/9/12. Fragment storage
    # G0 @1/2 + G2 @1, uniforms G0 @0/4/11/19 + G1 @0 + G2 @16,
    # samplers G0 @7/10/16 + G2 @15 + G3 @8, all 16 sampled views.
    limits = (4, 12, 16, 16, 0)
    for total, minimum in ((p.vertex, (4, 7, 4, 0, 0)), (p.fragment, (3, 6, 16, 5, 0))):
        if (type(total) is not tuple or len(total) != len(limits) or
                any(type(x) is not int or not lo <= x <= hi
                    for x, lo, hi in zip(total, minimum, limits))):
            raise ValueError("field stage over budget or missing inputs")
    signature = p.vertex, p.fragment
    if reflected.get(program, signature) != signature:
        raise ValueError("different reflected layout in one program")
    if type(program.samples) is not int or program.samples not in (1, 4):
        raise ValueError("invalid field sample count")
    full = (1 << program.samples)-1
    if type(p.masks) is not tuple or not p.masks:
        raise ValueError("empty coverage trace")
    witnessed = set()
    for item in p.masks:
        if (type(item) is not tuple or len(item) != 3 or
                any(type(x) is not int or not 0 <= x <= full for x in item)):
            raise ValueError("invalid mask")
        raster, original, emitted = item
        if original != raster & emitted:
            raise ValueError("changed sample coverage")
        witnessed.add((raster, emitted))
    if len(witnessed) != (full+1)**2:
        raise ValueError("missing raster and emitted-mask controls")
    classes[program] = p.descriptor
    reflected[program] = signature


def paired_audit(rows, proofs, *, extras=()):
    """Conditional 43 + up to two separately funded keys. No shipping credit.

    The engine still has to certify graph-wide coverage, binding sizes,
    interstage limits, 128 MiB storage ranges, 16 KiB uniforms, spills,
    occupancy, timing and the full two-wave seal against this new manifest.
    """
    expected = paired_programs()
    if (type(rows) is not dict or rows.keys() != expected.keys() or
            any(not identical(rows[k], v) for k, v in expected.items()) or
            type(proofs) is not dict or set(proofs) != set(FIELD_SITES) or
            type(extras) is not tuple or any(type(b) is not bytes or not b for b in extras)):
        raise ValueError("unverified paired manifest")
    classes = {}
    reflected = {}
    for site in FIELD_SITES:
        verify_field(site, rows[site], proofs[site], classes, reflected)
    count = len(set(rows.values())) + len(extras)
    if len(set(classes.values()).union(extras)) != 2 + len(extras) or count > thermal.CAP:
        raise ValueError("merged views or exhausted reserve")
    return count


def pressure(*, crops=16, extra=0, reuse=False, switch=False, shared=False, lists=None):
    """Three fully backed frames, both queues, independent clip banks.

    Start with the worst eligible campaign row. Only omit the current R11
    charge on a truly fixed boot. Old controls contain no extra R11 sets.
    Repeat the unassigned renderer balance on both retiring generations.
    Retain the entire soft path backing. D43 uses one exclusive 256-row
    2560-wide RGBA16F strip. Another copy, encoder or driver costs extra.
    """
    if (type(crops) is not int or not 1 <= crops <= 256 or
            type(extra) is not int or extra < 0 or
            any(type(x) is not bool for x in (reuse, switch, shared))):
        raise ValueError("invalid pressure fixture")
    row = max((r for r in h.ml.placements() if r.tier_ok and r.geometry_ok and r.shared == shared),
              key=lambda r: r.peak)
    warm = h.ml._charges().increases[2]
    # C6 R32U array plus D32 scratch, metadata, upload and mirror.
    c6 = 65536*(crops+1) + 3*PAGE
    # Three independent meter states/partials, per-draw uniforms and
    # projection copy scratch at a page each. Plus UX10 and L5 reservations.
    meter = 5*PAGE
    per_set = c6 + meter
    base = h.assess(row, trace=h.ordered(row) if reuse else None, lists=lists).peak
    retired = h.ml.pages(15578240)*PAGE
    # Every R11 generation requires separate exact share storage. Three
    # padded R16F surfaces are a floor. If the SMAA neighborhood cannot
    # reuse proven retired storage, add a separate compatible destination.
    shares = (row.old+1)*h.ml.pages(thermal.SIDECAR_BYTES)*PAGE if switch else 0
    return (base + (2*warm + shares if switch else -warm) + row.old*retired +
            (row.old+1)*per_set + 2560*256*8 + 160*1024 + PAGE + extra)


@dataclass(frozen=True)
class Trial:
    ambient: int
    slots: int
    controls: int
    delivered: int
    upper_milli_c: int
    native: bool
    counters: bool
    throttles: int
    rt_allocations: int
    recreations: int
    drift: int
    breaches: int
    quality_changes: int
    critical: bool


def _complete(t):
    if type(t) is not Trial or any(type(x) is not bool for x in (t.native, t.counters, t.critical)):
        return False
    if any(type(x) is not int or x < 0 for x in
           (t.ambient, t.slots, t.controls, t.delivered, t.upper_milli_c, t.throttles,
            t.rt_allocations, t.recreations, t.drift, t.breaches, t.quality_changes)):
        return False
    return (t.ambient in (25, 38) and t.counters and not t.critical and
            (t.slots, t.controls, t.delivered) == (SLOTS, 2*SLOTS, SLOTS) and
            not (t.rt_allocations or t.recreations or t.drift or t.breaches))


def trial_ok(t):
    """Strict unchanged-work control at either ambient. See soak() for S98."""
    return (_complete(t) and t.native and not t.throttles and not t.quality_changes
            and t.upper_milli_c <= 45000 and
            (t.ambient == 25 or t.upper_milli_c <= 43850))


def soak(chip, native, adaptive, *, changes, peaks, environment="still"):
    """ML S98 paired arithmetic. Report safety, overall target and device model.

    Require a separate successful native 25 C control. The 38 C treatment
    enables adaptive policy even if no rung was needed. 'changes' is the
    authorized transition count from the independent policy replay. Peaks
    bound the hottest temperature over *whole* intervals, including sensor
    and between-sample uncertainty. They are not point readings. Checkpoints
    retain cumulative upper maxima at 15, 30 and 60 minutes.
    """
    # Modeled ML equilibrium, capacity 8.2. Report breeze and still air separately.
    if (type(chip) is not str or chip not in ("SD865", "A14")
            or type(environment) is not str or environment not in ("still", "breeze")
            or not trial_ok(native)
            or native.ambient != 25 or not _complete(adaptive) or adaptive.ambient != 38
            or type(changes) is not int or not 0 <= changes <= SLOTS
            or adaptive.quality_changes != changes or type(peaks) is not tuple):
        raise ValueError("missing or inconsistent S98 treatment")
    checkpoints = []
    cursor = low = high = 0
    for event in peaks:
        if (type(event) is not tuple or len(event) != 4
                or any(type(n) is not int for n in event)):
            raise ValueError("missing temperature bounds")
        first, stop, lower, upper = event
        if (first != cursor or not first < stop <= 3600000 or not 0 <= lower <= upper
                or any(first < cut < stop for cut in (900000, 1800000))):
            raise ValueError("missing, overlapping or unbounded temperature interval")
        cursor = stop
        low, high = max(low, lower), max(high, upper)
        if cursor in (900000, 1800000, 3600000):
            checkpoints.append(high)
    if cursor != 3600000 or high != adaptive.upper_milli_c:
        raise ValueError("incomplete or mismatched temperature trace")

    def status(ceiling):
        return "exceeded" if low > ceiling else "open" if high > ceiling else "within"

    model = s98.BREEZE[chip] if environment == "breeze" else s98.TARGET
    return status(45000), status(s98.TARGET), status(model), tuple(checkpoints)


def fixed_color(sample, layers, split):
    """D17 ordered projection over one stored sample in one color channel.

    Layer = (four-bit coverage, light, mask opacity, additive share).
    This arithmetic oracle requires the source to determine every weight
    before blending. It cannot authorize pairing, reassociation or feedback.
    """
    def store(x):
        return unpack("<e", pack("<e", x))[0]

    if type(sample) is not int or sample not in range(4) or type(split) is not bool:
        raise ValueError("invalid projection")
    # Snapshot once. A generator must present exactly the same ordered
    # layers to the alpha pass, including fully additive and black draws.
    layers = tuple(tuple(layer) for layer in layers)
    for coverage, light, a, additive in layers:
        if (type(coverage) is not int or not 0 <= coverage <= 15 or
                any(type(x) not in (int, float) or not isfinite(x) for x in (light, a, additive))
                or not 0 <= a <= 1 or not 0 <= additive <= 1):
            raise ValueError("invalid effect layer")
    color, alpha = 1., 0.
    for channel in (("rgb", "alpha") if split else ("both",)):
        for coverage, light, a, additive in layers:
            if coverage & (1 << sample):
                if channel != "alpha":
                    color = store(light + color*(1-a*(1-additive)))
                if channel != "rgb":
                    alpha = store(a + alpha*(1-a))
    return color, alpha


LEGACY_SITES = (("17A", "cast.legacy"), ("pre", "crop.legacy"), ("pre", "portal.crop.legacy"),
                ("17A", "portal.legacy"), ("17B", "main.legacy"))


def route_list(rows, slot, lod, width, *, base=0, maps=4, topology="TriangleList"):
    """Separate independent per-slot bindings, never a 160 MiB bound range.

    Each compact index stream was verified by geometry.upload. The width
    lives in set_index_buffer on lists. Only strips key a restart format.
    No rebasing or implicit raw storage copy. A non-bindable source, fifth
    map or different material semantics invalidates the shared route.
    """
    if (any(type(x) is not int for x in (slot, lod, width, base, maps)) or
            not 0 <= slot < h.geo.SLOTS or lod not in range(3) or width not in (2, 4)
            or base or not 0 <= maps <= 4 or topology != "TriangleList"):
        raise ValueError("unqualified legacy draw")
    if type(rows) is not dict:
        raise ValueError("missing legacy route")
    for bucket, site in LEGACY_SITES:
        if (bucket, site) not in rows or (bucket, site.replace("legacy", "hero")) not in rows:
            raise ValueError("missing legacy or hero route")
        program = rows[bucket, site]
        if (type(program) is not Program or
                not identical(program, rows[bucket, site.replace("legacy", "hero")]) or
                (bucket == "pre" and not identical(program, rows["pre", "crop.legacy"])) or
                program.primitive != "list/back" or program.buffers):
            raise ValueError("legacy descriptor split")
    counts = h.geo.LOD0, h.geo.LOD1, h.geo.LOD2
    return width*sum(counts[:lod]), counts[lod], h.geo.VERTICES >> (0, 1, 3)[lod]


PLANE = 8*h.geo.VERTICES


def legacy_vertex(stream, index, prefix, *, offsets=(0, PLANE, 2*PLANE)):
    """Six u32 words. Bases are draw data within one G2 storage binding."""
    if type(stream) not in (bytes, bytearray, memoryview):
        raise ValueError("unsupported storage")
    raw = memoryview(stream)
    if (not raw.c_contiguous or raw.nbytes > 128*1024*1024 or raw.nbytes % 4
            or type(index) is not int or type(prefix) is not int or
            not 0 <= index < prefix <= h.geo.VERTICES or
            type(offsets) is not tuple or len(offsets) != 3 or
            any(type(off) is not int or off < 0 or off % 4 or off+PLANE > raw.nbytes
                for off in offsets) or
            any(a+PLANE > b for a, b in zip(sorted(offsets), sorted(offsets)[1:]))):
        raise ValueError("legacy stream bounds")
    return tuple(unpack_from("<II", raw, off + 8*index) for off in offsets)


def ocean_corner(index, pairs, rows, provoking=0):
    """D15 procedural polar strip to list with a fresh strip per row.

    Each ring row contributes 2*pairs vertices and 2*pairs-2 triangles.
    Preserve every primitive, even coincident end vertices. The backend
    must certify its source convention. Rotate to put the original flat
    source first in the list. Never infer parity through a restart.
    """
    if (any(type(x) is not int for x in (index, pairs, rows, provoking))
            or pairs < 2 or rows < 1 or provoking not in (0, 1, 2)
            or not 0 <= index < 3*(2*pairs-2)*rows <= 0xffffffff):
        raise ValueError("uncertified radial grid")
    row, within = divmod(index, 3*(2*pairs-2))
    triangle, lane = divmod(within, 3)
    order = (0, 2, 1) if triangle % 2 else (0, 1, 2)
    source = triangle + order[(lane+order.index(provoking)) % 3]
    return row + (source & 1), source // 2


class FixedBoot(unittest.TestCase):
    def test_all_legacy_grid_draws(self):
        from array import array
        rows = programs(compact=True)
        geo = h.geo
        levels = [geo.topology(columns) for columns in (256, 128, 32)]
        # Topology and indices are exactly the same across all 80 grids.
        # Verify the full three-LOD chain once, then each routed subrange.
        wide = sum(levels, array("I"))
        narrow = b"".join(geo.upload(level, prefix)
                          for level, prefix in zip(levels, (32768, 16384, 4096)))
        self.assertEqual(tuple(v for v, in iter_unpack("<H", narrow)), tuple(wide))
        raw = bytearray(24*geo.VERTICES)
        ranges = [(sum(map(len, levels[:i])), len(level), max(level)+1)
                  for i, level in enumerate(levels)]
        for slot in range(geo.SLOTS):
            for lod in range(3):
                for width in (2, 4):
                    offset, count, prefix = route_list(rows, slot, lod, width)
                    self.assertEqual((offset//width, count, prefix), ranges[lod])
                for idx in (0, prefix-1):
                    values = tuple((slot*geo.VERTICES+idx, i+lod*3) for i in range(3))
                    for i, words in enumerate(values):
                        at = 8*(i*geo.VERTICES+idx)
                        raw[at:at+8] = pack("<II", *words)
                    self.assertEqual(legacy_vertex(raw, idx, prefix), values)
                with self.assertRaises(ValueError):
                    legacy_vertex(raw, prefix, prefix)
        for override in (dict(base=1), dict(maps=5), dict(topology="TriangleStrip")):
            with self.assertRaises(ValueError):
                route_list(rows, 0, 0, 2, **override)
        # Both views must reuse one visibility descriptor. Splitting the
        # portal crop alone already exceeds the compact profile's cap.
        portal = ("pre", "portal.crop.legacy")
        broken = rows.copy()
        del broken[portal]
        with self.assertRaises(ValueError):
            route_list(broken, 0, 0, 2)
        broken[portal] = replace(rows[portal], recipe="portal.split")
        self.assertEqual(len(set(broken.values())), 46)
        with self.assertRaises(ValueError):
            route_list(broken, 0, 0, 2)
        broken["pre", "portal.crop.hero"] = broken[portal]
        with self.assertRaises(ValueError):
            route_list(broken, 0, 0, 2)
        # Four separate legacy keys if the two visibility draws still share.
        for site in LEGACY_SITES:
            rows[site] = replace(rows[site], recipe="split." + rows[site].recipe)
        self.assertEqual(len(set(rows.values())), 49)
        with self.assertRaises(ValueError):
            route_list(rows, 0, 0, 2)

    def test_conditional_fit(self):
        fixed = programs(compact=True)
        self.assertEqual(audit(fixed, 4, compact=True), 45)
        self.assertEqual(fixed["17A", "snow"], fixed["17A", "interaction"])
        self.assertEqual(len(fixed["17A", "snow"].targets), 3)
        self.assertEqual(fixed["17B", "main.hero"], fixed["17B", "main.fringe"])
        self.assertEqual(fixed["17B", "main.hero"].mask, "explicit4")
        self.assertEqual(fixed["17A", "probe_capture"].depth, (D16, "greater", True))
        self.assertEqual(fixed["17A", "probe_pack"].targets[0][0], "R32Uint")
        self.assertEqual(fixed["pre", "P03"], fixed["pre", "portal.P03"])
        self.assertEqual(fixed["17B", "main.actor_hull"], fixed["17B", "main.dissolve_hull"])
        with self.assertRaises(ValueError):
            audit(fixed, 4)

    def test_fixed_boot_and_spatial_control(self):
        fixed = programs(compact=True)
        self.assertEqual(breakdown(4), {"compute": 1, "17A": 24, "pre": 4,
                                         "17B": 9, "17C": 4, "17D": 5, "VX4": 2})
        self.assertEqual(breakdown(4, compact=True), {"compute": 1, "17A": 22, "pre": 4,
                                                      "17B": 8, "17C": 3, "17D": 5, "VX4": 2})
        for compact, main, smaa, union in ((False, 49, 51, 66), (True, 45, 48, 61)):
            keys = set(programs(4, compact=compact).values())
            independent = set(programs(1, compact=compact).values())
            self.assertEqual((len(keys), len(independent), len(keys | independent)), (main, smaa, union))
            with self.assertRaises(ValueError):
                audit(programs(1, compact=compact), 1, compact=compact)
        for (bucket, site), key in fixed.items():
            if bucket in ("17B", "17C", "VX4"):
                self.assertEqual((key.samples, key.targets[0][0]), (4, RGBA), site)
                self.assertEqual(key.depth[0], D32)
        self.assertEqual(fixed["17B", "main.fringe"].mask, "explicit4")
        self.assertEqual(fixed["17A", "portal.masked_hair"].samples, 1)
        self.assertEqual(fixed["pre", "P03"], fixed["pre", "crop.hero"])
        self.assertNotEqual(fixed["pre", "P03"], fixed["pre", "crop.near"])
        self.assertNotEqual(fixed["17B", "main.terrain"], fixed["17A", "portal.terrain"])
        self.assertEqual(fixed["17D", "grid"], fixed["17D", "flare"])
        self.assertNotEqual(fixed["17D", "ui"], fixed["17D", "grade"])

    def test_program_receipts(self):
        # Synthetic byte identities only. The release comparison uses
        # independent cooker and creation records before backend caching.
        sites = {site: repr(desc).encode() for site, desc in programs(compact=True).items()}
        spawn = SPAWN_FLOOR.union({("17B", "main.sky")})
        options = dict(compact=True, spawn_sites=spawn, module_bytes=128*1024, seed_bytes=384*1024)
        early = {sites[site] for site in spawn}
        descriptors = set(sites.values())
        builds = sorted(((blob, int(blob not in early)) for blob in descriptors), key=lambda b: b[1])
        self.assertEqual(verify_builds(sites, builds + [builds[-1]], **options), (45, 46))
        self.assertEqual(verify_builds(sites, builds, **dict(options, seed_bytes=0)), (45, 45))
        # A smaller seed does not free room for the 135 KiB module control.
        with self.assertRaises(ValueError):
            verify_builds(sites, builds, **dict(options, seed_bytes=0, module_bytes=135*1024))
        for missing in early:
            delayed = sorted(((blob, int(blob == missing or wave)) for blob, wave in builds),
                             key=lambda b: b[1])
            with self.assertRaises(ValueError):
                verify_builds(sites, delayed, **options)
        for site in SPAWN_FLOOR:
            with self.assertRaises(ValueError):
                verify_builds(sites, builds, **dict(options, spawn_sites=spawn-{site}))
        # 2 RGB + 2 masks + 2 cutouts + 1 shared field blocker +
        # 2 hulls + 4 shared actor programs (shadow, visibility, both views).
        self.assertEqual(len(vx_subset(sites)), 13)
        self.assertTrue(vx_subset(sites) <= descriptors)
        broken = dict(sites)
        broken["17A", "portal.legacy"] += b"changed shader"
        for plan, receipts in ((broken, builds), (sites, builds[:-1]),
                               (sites, [(x, 1) for x in descriptors]),
                               (sites, [list(builds[0])] + builds[1:]),
                               (sites, builds + [None]),
                               (sites, builds + [(b"unplanned", 1)]),
                               (sites, builds + [(builds[0][0], 2)])):
            with self.assertRaises(ValueError):
                verify_builds(plan, receipts, **options)
        for key, wrong in (("spawn_sites", frozenset()), ("seed_bytes", 384*1024+1),
                           ("seed_bytes", -1), ("seed_bytes", True), ("module_bytes", 0),
                           ("module_bytes", 128*1024+1), ("module_bytes", True)):
            with self.assertRaises(ValueError):
                verify_builds(sites, builds, **dict(options, **{key: wrong}))

    def test_ordered_layers_preserve_depth_and_world_share(self):
        # D39 equal-depth spark behind water. At the tie, draw 1/4
        # premultiplied light over a unit spark. The opaque underside
        # extinguishes the spark completely but still keeps world share.
        def at_tie(program, opacity):
            _, writes, (rgb, alpha) = program.targets[0]
            old = (1., .25)
            if program.depth[1] == "greater":
                return old
            factors = {"one": 1., "zero": 0., "1-srcA": 1-opacity}
            color = .25*factors[rgb[0]] + old[0]*factors[rgb[1]]
            share = opacity*factors[alpha[0]] + old[1]*factors[alpha[1]]
            return color, share if "a" in writes else old[1]

        # The four-corner weather source is a strip ordered 0 1 2 3.
        # Keep its first provoking corner and reverse the second winding.
        corners = [ocean_corner(i, 2, 1) for i in range(6)]
        self.assertEqual([2*x+y for y, x in corners], [0, 1, 2, 1, 3, 2])
        for samples in (1, 4):
            for compact in (False, True):
                rows = programs(samples, compact=compact)
                for bucket, view in (("17C", "main."), ("17A", "portal.")):
                    def layer(role):
                        return rows[bucket, view + role]
                    self.assertEqual(layer("inland"), layer("weather"))
                    self.assertEqual(layer("inland") == layer("ocean"), compact)
                    for role in ("inland", "ocean", "weather"):
                        p = layer(role)
                        self.assertEqual(p.depth, (D32, "greater_equal", False))
                        self.assertEqual(at_tie(p, .75), (.5, .25))
                        self.assertEqual(at_tie(p, 1.), (.25, .25))
                        self.assertEqual(p.targets, ((RGBA, "rgb", (("one", "1-srcA"),
                                                                   ("zero", "one"))),))
                        self.assertEqual(p.primitive, "strip/u16/none"
                                         if role == "ocean" and not compact else "list/none")
                    wrong = replace(layer("inland"), targets=((RGBA, "rgba", OVER),))
                    self.assertEqual(at_tie(wrong, .75), (.5, .8125))
                    self.assertEqual(layer("glass"), layer("slime"))
                    for role in ("glass", "slime", "eye", "through_hair"):
                        p = layer(role)
                        compare = "greater" if role in ("glass", "slime") else "greater_equal"
                        self.assertEqual(p.depth, (D32, compare, False))
                        self.assertEqual(p.primitive, "list/back")
                        self.assertEqual(p.targets, ((RGBA, "rgba", (("srcA", "1-srcA"),
                                                                    ("zero", "one"))),))
        # Neither precipitation nor CR4 has a free second layout. Splitting
        # one role in both views costs two, exhausting the paired reserve.
        for role in ("weather", "slime"):
            for rows, count in ((programs(compact=True), 47), (paired_programs(), 45)):
                for bucket, view in (("17C", "main."), ("17A", "portal.")):
                    site = bucket, view + role
                    rows[site] = replace(rows[site], recipe=view + role)
                self.assertEqual(len(set(rows.values())), count)

    def test_reject_omission_even_when_count_still_fits(self):
        for site in programs(compact=True):
            rows = programs(compact=True)
            del rows[site]
            with self.assertRaises(ValueError):
                audit(rows, 4, compact=True)
        for role in ("book", "main.grime", "main.arms", "main.far"):
            rows = programs(compact=True)
            origin = rows["17B", role]
            rows["17B", role] = replace(origin, recipe="specialized." + role)
            self.assertEqual(len(set(rows.values())), 46)
            with self.assertRaises(ValueError):
                audit(rows, 4, compact=True)
        for role in ("WL4_list", "C6_depth_split", "B14", "D6_strip", "cold_escape",
                     "portal_second_layout", "C6_through_hair", "PX4_export", "skirt"):
            with self.assertRaises(ValueError):
                audit(programs(compact=True), 4, compact=True, extra=(role,))
        # 1 coarse MRT proxy, 1 accumulation, 1 main-pass composite at minimum.
        with self.assertRaises(ValueError):
            audit(programs(compact=True), 4, compact=True, extra=("proxy", "soft_MRT", "soft_composite"))
        with self.assertRaises(ValueError):
            audit(programs(compact=True), 4, compact=True, late=1)
        with self.assertRaises(ValueError):
            programs(True)

        for invalid in (True, 4.0):
            rows = programs(compact=True)
            site = ("17A", "probe_pack") if invalid is True else ("17B", "main.hero")
            rows[site] = replace(rows[site], samples=invalid)
            with self.assertRaises(ValueError):
                audit(rows, 4, compact=True)

    def test_raw_stream_offsets(self):
        slab = bytearray(4*PLANE)
        offsets = (2*PLANE+4, 0, PLANE)
        for i, at in enumerate(offsets):
            slab[at:at+8] = pack("<II", i, 0)
        self.assertEqual(legacy_vertex(slab, 0, 1, offsets=offsets), ((0, 0), (1, 0), (2, 0)))
        for invalid in (1, 4, PLANE, -4, 3*PLANE+4, True, 2.*PLANE):
            with self.assertRaises(ValueError):
                legacy_vertex(slab, 0, 1, offsets=(invalid, 0, PLANE))

    def test_strip_to_procedural_list(self):
        # Single draw, no new IB. Pay 3*(2*N-2) vertex invocations per row
        # instead of 2*N, including every wave evaluation and flat output.
        # Compare fan winding and designated provoking vertex independently.
        for n in (2, 3, 32, 128):
            for row in range(3):
                strip = [(row+d, col) for col in range(n) for d in (0, 1)]
                for tri in range(2*n-2):
                    for flat in range(3):
                        base = 3*(row*(2*n-2)+tri)
                        actual = [ocean_corner(base+i, n, 3, flat) for i in range(3)]
                        expected = strip[tri:tri+3]
                        self.assertEqual(actual[0], expected[flat])
                        if tri & 1:
                            expected[0], expected[1] = expected[1], expected[0]
                        self.assertIn(actual, [expected[i:]+expected[:i] for i in range(3)])
            with self.assertRaises(ValueError):
                ocean_corner(3*(2*n-2)*3, n, 3)
        for args in ((0, 1, 2), (1, 2, True), (0, 2**32, 1)):
            with self.assertRaises(ValueError):
                ocean_corner(*args)

    def test_full_rate_rgb_and_alpha_projections(self):
        from itertools import permutations
        rows = programs()
        self.assertEqual(rows["VX4", "main.light.soft"], rows["VX4", "main.light.quad"])
        self.assertNotEqual(rows["VX4", "main.light.soft"], rows["VX4", "main.mask.soft"])
        layers = ((15, 1.0, .625, 0.), (13, 0., .5, 1.), (7, .125, .375, .25))
        for ordering in permutations(layers):
            for sample in range(4):
                self.assertEqual(fixed_color(sample, ordering, True),
                                 fixed_color(sample, ordering, False))
                self.assertEqual(fixed_color(sample, iter(ordering), True),
                                 fixed_color(sample, ordering, False))
                self.assertEqual(fixed_color(sample, map(iter, ordering), True),
                                 fixed_color(sample, ordering, False))
        self.assertNotEqual(fixed_color(0, layers, True), fixed_color(0, layers[::-1], True))
        self.assertEqual(fixed_color(0, [layers[1]], True), (1., .5))
        self.assertEqual(fixed_color(1, [layers[1]], True), (1., 0.))
        for bad in ((16, 1., 1., 1.), (-1, 1., 1., 1.), (True, 1., 1., 1.),
                    (7, float("nan"), 1., 1.), (4, 1., 1.1, 0.), (4, 1., 1., -.1)):
            with self.assertRaises(ValueError):
                fixed_color(0, [bad], True)
        for sample in (-1, 4, True):
            with self.assertRaises(ValueError):
                fixed_color(sample, layers, True)

    def test_grass_arriving_during_a_bare_field_build(self):
        # 4aee1aae pipelines.rs:3598-3608,4333-4342. Trails are off, so
        # the edge changes the field generation alone. A warmed clone or
        # shader reload must still match the snapshot it was built from.
        def load(state, *, declared=False, kinds=False):
            fingerprint, edge = state
            if edge or not (declared or kinds):
                return state
            mesh, field, count, prepass = fingerprint
            return (mesh, field+1, count, prepass), True

        def adopt(live, clone, *, legacy=False):
            def key(state):
                mesh, field, count, prepass = state[0]
                return (mesh, count, prepass) if legacy else state[0]
            return clone if identical(key(live), key(clone)) else live

        pending = ((5, 7, 31, False), False)
        for arrival in (dict(declared=True), dict(kinds=True)):
            live = load(pending, **arrival)
            self.assertFalse(adopt(live, pending, legacy=True)[1])
            self.assertEqual(adopt(live, pending), ((5, 8, 31, False), True))
            self.assertEqual(load(live), live)  # later bare load
            self.assertEqual(load(live, **arrival), live)
            fresh = (live[0], True)
            self.assertIs(adopt(live, fresh), fresh)
            for stale in ((4, 8, 31, False), (5, 8, 30, False), (5, 8, 31, True)):
                self.assertIs(adopt(live, (stale, True)), live)

    def test_field_pair_is_an_independent_sensitivity(self):
        rows = paired_programs()
        # The field layout is part of the warm descriptor even for a site
        # with no grass. Keep the dedicated fallback at the same minimum.
        sites = {s: repr((v, FIELD_G2, FIELD_G3) if s in FIELD_SITES else v).encode()
                 for s, v in rows.items()}
        proofs = {}
        for site in FIELD_SITES:
            n = rows[site].samples
            # Synthetic exact references. Opaque controls use every sample,
            # cutouts sweep every possible mask including single-bit edges.
            full = (1 << n)-1
            masks = tuple((r, r & m, m) for r in range(full+1) for m in range(full+1))
            name = repr(site).encode()
            proofs[site] = FieldProof(name, name, sites[site],
                                      FIELD_G2, FIELD_G3, (4, 10, 8, 4, 0),
                                      (4, 9, 16, 8, 0), masks)
        original = programs(compact=True)
        self.assertEqual({s for s in original if original[s] != rows[s]}, set(FIELD_SITES))
        self.assertEqual(audit(original, 4, compact=True), 45)
        self.assertEqual(paired_audit(rows, proofs), 43)
        opts = dict(compact=True, paired=proofs, spawn_sites=SPAWN_FLOOR,
                    module_bytes=128*1024, seed_bytes=384*1024, extras=(b"A", b"B"))
        warm = [(blob, 0) for blob in set(sites.values())] + [(b"A", 0), (b"B", 0)]
        self.assertEqual(verify_builds(sites, warm, **opts), (45, 45))
        # Line 47 bound the coarse map, albedo array and TerrainDraw. Refuse
        # that layout even when all five roles on both views agree on it.
        self.assertEqual((FIELD_G2[11], len(FIELD_G2)), (None, 17))
        for size in (400, 496, 623, 624):
            stale = (FIELD_G2[:11] + ("coarse_u32",) + FIELD_G2[12:] +
                     ("albedo_array", f"ground{size}"))
            with self.assertRaises(ValueError):
                paired_audit(rows, {s: replace(p, g2=stale) for s, p in proofs.items()})
        for grass in (("17B", "main.grass"), ("17A", "portal.grass")):
            key = sites[grass]
            early = dict(opts, spawn_sites=SPAWN_FLOOR | {grass})
            later = [event for event in warm if event[0] != key] + [(key, 1)]
            # A later first use still needs the exact layout before the
            # seal. A spawn dependency must be ready in wave 0.
            self.assertEqual(verify_builds(sites, later, **opts), (45, 45))
            self.assertEqual(verify_builds(sites, warm, **early), (45, 45))
            with self.assertRaises(ValueError):
                verify_builds(sites, later, **early)
            with self.assertRaises(ValueError):
                verify_builds(sites, warm + [(key, 2)], **opts)
            with self.assertRaises(ValueError):
                verify_builds(sites, later[:-1]+[(key.replace(b"None, 'relative_height'",
                                                               b"'coarse_u32', 'relative_height'"), 0)], **early)
        for incomplete in (warm[:-1], warm[:-1]+[(b"B", 1)]):
            with self.assertRaises(ValueError):
                verify_builds(sites, incomplete, **opts)
        other = {k: (v+b"changed" if k in FIELD_SITES else v) for k, v in sites.items()}
        with self.assertRaises(ValueError):
            verify_builds(other, [(b,0) for b in set(other.values())]+warm[-2:], **opts)
        missing = FIELD_SITES[0]
        with self.assertRaises(ValueError):
            paired_audit(rows, {**proofs, missing: replace(proofs[missing], masks=proofs[missing].masks[1:])})
        self.assertEqual(paired_audit(rows, proofs, extras=(b"one", b"two")), 45)
        for extra in ((b"a", b"b", b"c"), (b"a", b"a"), (proofs[missing].descriptor,)):
            with self.assertRaises(ValueError):
                paired_audit(rows, proofs, extras=extra)
        # An undercount shared by every site would pass a pure equality check.
        for stage, minimum in (("vertex", (4, 7, 4, 0, 0)), ("fragment", (3, 6, 16, 5, 0))):
            for i, value in enumerate(minimum):
                if value:
                    low = minimum[:i] + (value-1,) + minimum[i+1:]
                    with self.subTest(stage=stage, counts=low), self.assertRaises(ValueError):
                        paired_audit(rows, {s: replace(p, **{stage: low}) for s, p in proofs.items()})
        for site, p in proofs.items():
            omitted = proofs.copy()
            del omitted[site]
            with self.assertRaises(ValueError):
                paired_audit(rows, omitted)
            for field, value in (("descriptor", b"separate"), ("observed", b"bad tint"),
                                 ("vertex", (5, 10, 8, 4, 0)), ("fragment", (4, 9, 17, 8, 0)),
                                 ("vertex", (4, 9, 8, 4, 0)), ("fragment", (3, 9, 16, 8, 0)),
                                 ("g2", FIELD_G2[:16]), ("g3", FIELD_G3[::-1]),
                                 ("masks", ((0, 0, 0),)), ("masks", p.masks+((1, 0, 1),))):
                broken = proofs.copy()
                broken[site] = replace(p, **{field: value})
                with self.assertRaises(ValueError):
                    paired_audit(rows, broken)
            for field, value in (("mask", "hardware_A2C"), ("primitive", "strip/u16/none"),
                                 ("depth", (D32, "equal", False)), ("buffers", ("new",)),
                                 ("targets", ((RGBA, "rgb", None),))):
                broken = rows.copy()
                broken[site] = replace(rows[site], **{field: value})
                with self.assertRaises(ValueError):
                    paired_audit(broken, proofs)

    def test_fully_backed_overlap(self):
        # No warm-set subtraction on an admitted transition. The larger
        # control is the historical R11 transition, not the SMAA key trial.
        self.assertEqual(pressure(), 1720936730)
        self.assertGreater(pressure(), h.ml.HARD)
        self.assertEqual(pressure(switch=True) - pressure(), 3*(13008896+1523712))
        self.assertEqual(pressure(reuse=True), 1638148378)
        self.assertGreater(pressure(reuse=True), h.ml.GUARD)
        # 'shared' requires the independent physical mesh identity proof
        # in test_m7_campaign_peak. Ordered scratch does not imply it.
        candidate = pressure(reuse=True, shared=True)
        self.assertEqual(candidate, 1604593946)
        self.assertEqual(h.ml.GUARD - candidate, 6018790)
        self.assertGreater(pressure(shared=True), h.ml.GUARD)
        self.assertGreater(pressure(reuse=True, shared=True, switch=True), h.ml.GUARD)
        self.assertGreater(pressure(reuse=True, shared=True, extra=6018791), h.ml.GUARD)
        self.assertGreater(pressure(reuse=True, shared=True, crops=64), h.ml.GUARD)
        self.assertEqual(pressure(crops=17) - pressure(), 3*65536)
        for invalid in (dict(crops=0), dict(extra=-1), dict(reuse=1)):
            with self.assertRaises(ValueError):
                pressure(**invalid)

    def test_steady_only_cannot_certify_the_list_transition(self):
        self.assertEqual(pressure(reuse=True, lists=h.Lists(80, 1, 1)), 1596827930)
        original = max(r.peak for r in h.ml.placements() if r.geometry_ok and r.tier_ok)
        attempt = h.transition(extra=pressure()-original)
        self.assertLess(attempt["loading_margin"], 0)
        self.assertIsNone(attempt["max_retained"])

    def test_no_credit_for_reduced_work_or_missing_telemetry(self):
        # Synthetic oracle controls, never device observations. For this
        # comparison hold even the hot arm at the same workload and scale.
        # Separate D43 adaptive/shutdown runs remain mandatory.
        hot = Trial(38, SLOTS, 2*SLOTS, SLOTS, 43850, True, True, 0, 0, 0, 0, 0, 0, False)
        for t in (hot, replace(hot, ambient=25)):
            self.assertTrue(trial_ok(t))
            for field, value in (("ambient", 26), ("slots", SLOTS-1), ("controls", 216001),
                                 ("delivered", SLOTS-1), ("native", False), ("counters", False),
                                 ("throttles", 1), ("rt_allocations", 1), ("recreations", 1),
                                 ("drift", 1), ("breaches", 1), ("quality_changes", 1),
                                 ("critical", True), ("upper_milli_c", 45001),
                                 ("upper_milli_c", float("nan"))):
                self.assertFalse(trial_ok(replace(t, **{field: value})))
        self.assertFalse(trial_ok(replace(hot, upper_milli_c=43851)))

    def test_s98_treatment_and_cumulative_temperature_bounds(self):
        cold = Trial(25, SLOTS, 2*SLOTS, SLOTS, 40500, True, True, 0, 0, 0, 0, 0, 0, False)
        hot = replace(cold, ambient=38, native=False, upper_milli_c=43850, quality_changes=3)
        peaks = ((0, 900000, 41500, 41800), (900000, 1800000, 43500, 43850),
                 (1800000, 3600000, 42500, 43000))
        # The breeze point is 43.72 C. The bounds straddle it until the lower one passes it.
        for environment, low, target in (("breeze", 43500, "open"), ("breeze", 43720, "open"),
                                         ("breeze", 43721, "exceeded"), ("still", 43500, "within"),
                                         ("still", 43721, "within")):
            trace = (peaks[0], (900000, 1800000, low, 43850), peaks[2])
            for chip in ("SD865", "A14"):
                result = soak(chip, cold, hot, changes=3, peaks=trace, environment=environment)
                self.assertEqual(result, ("within", "within", target, (41800, 43850, 43850)))
        self.assertRaises(ValueError, soak, "A14", cold, hot, changes=3, peaks=peaks,
                          environment="native")
        for low, high, absolute in ((43851, 45000, "within"), (45000, 45001, "open"),
                                    (45001, 45200, "exceeded")):
            evidence = peaks[:2]+((1800000, 3600000, low, high),)
            self.assertEqual(soak("A14", cold, replace(hot, upper_milli_c=high),
                                  changes=3, peaks=evidence)[:3],
                             (absolute, "exceeded", "exceeded"))
        for a, b, changes, trace in ((hot, hot, 3, peaks), (replace(cold, throttles=1), hot, 3, peaks),
                                      (cold, hot, 2, peaks), (cold, hot, True, peaks),
                                      (cold, hot, 3, peaks[:-1]), (cold, hot, 3, peaks[1:]),
                                      (cold, hot, 3, peaks+peaks),
                                      (cold, hot, 3, ((0, 3600000, 43000, 43850),))):
            self.assertRaises(ValueError, soak, "SD865", a, b, changes=changes, peaks=trace)
        for patch in (dict(critical=True), dict(breaches=1), dict(counters=False), dict(drift=1),
                      dict(rt_allocations=1), dict(upper_milli_c=43851), dict(slots=SLOTS-1)):
            self.assertRaises(ValueError, soak, "A14", cold, replace(hot, **patch),
                              changes=3, peaks=peaks)


if __name__ == "__main__":
    unittest.main()
