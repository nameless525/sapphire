"""Joint ML prewarm trial. Run python3 -ISB designs/tools/test_m7_floor_boot.py.

One device and build, two reachable attachment profiles. Use the aperture
cook only. All bytes, handles and microseconds here are synthetic controls.
No device, shader, driver cache, launch or switch is certified by this test.
"""
from dataclasses import dataclass, replace
from pathlib import Path
import sys
import unittest

if __package__:
    from . import m7_transfer as transfer, test_m7_thermal_views as views
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_transfer as transfer
    import test_m7_thermal_views as views


DEVICE = views.Device(b"adapter", b"driver", b"build", 4, True)
EPOCH = b"joint-ml-aperture-1"
LIMIT = 128*1024
BRANCHES = (("Continue", 168000), ("10k", 326800), ("100k", 428500))
identical = views.fixed.identical
# Independent visibility list and ordered M0 reads prescribed for EACH
# profile in this fixture. Equal projected areas break ties by owner.
TILES = ((94000, 3, (0, 0, 320, 295)), (94000, 7, (320, 0, 320, 295)))
ATLAS = ((b"M0", b"neutral", (5, 6, 7), TILES[0][2], (319.5, 294.5, 0.)),
         (b"M0", b"neutral", (5, 6, 7), TILES[1][2], (320.5, .5, 0.)))
# Role, format, width, height, samples, mip levels. Require the simultaneous
# wgpu usage union for each table, including the initial transfer.
LUTS = (("area", "RG8Unorm", 160, 560, 1, 1), ("search", "R8Unorm", 64, 16, 1, 1))
LUT_CAPS = frozenset(f"{fmt}:TEXTURE_BINDING+filter+COPY_DST:{n}x" for _, fmt, _, _, n, _ in LUTS)


@dataclass(frozen=True)
class Joint:
    device: views.Device
    fixed: views.Boot          # independent controls
    floor: views.Boot
    capabilities: frozenset
    spawn: tuple               # (profile, site), including shared dependencies
    modules: dict              # full descriptor bytes -> all module byte strings
    segment1: bytes            # actual framed, padded payloads
    seed: bytes
    builds: tuple              # (epoch, serial, wave, descriptor, live handle)
    seal: int                  # after the final creation, before first use
    lookup: tuple              # (epoch, serial, table descriptors, serial upload cuts)
    sites: tuple               # (epoch, serial, profile, role, handle, capture, compile_wait_us)
    vx_cold: tuple             # serial empty-cache creation costs incl. compile
    vx_us: int                 # inclusive elapsed, also pays waits and setup
    launch: tuple              # branch and cache trials before and after adding the upload


def _upload():
    """One verified read and two copies in a dedicated, serial pre-draw interval."""
    c = transfer.Capacity()
    ceil = transfer.w.ceil_div
    page = transfer.w.PAGE
    source = 0
    writes = []
    for _, fmt, width, height, _, _ in LUTS:
        row = width * views.fixed.h.metal.UNITS[fmt]
        source += row*height
        writes.append(ceil(row, 256)*256*height)
    cuts = [c.setup + ceil(source*1000000, c.source)]
    for size in writes:
        cuts.append(cuts[-1] + c.setup + ceil(size*1000000, c.stage))
    for step in (c.submit, c.fence, c.remap):
        cuts.append(cuts[-1]+step)
    mapped = sum(writes)
    return tuple(cuts), dict(source=source, mapped=mapped, serial_us=cuts[-1],
                             reserve=(ceil(source, page)+ceil(mapped, page))*page,
                             distinct_traffic=source+3*mapped)


def preload():
    return _upload()[1]


def _pack(records, capacity):
    # Fixture format. Charge 4 B length per record and zero tail including
    # final alignment. All modules, even Wave 1, fit here. No spilled reads.
    data = b"".join(len(x).to_bytes(4, "little")+x for x in records)
    if len(data) > capacity:
        raise ValueError("segment overflow")
    return data.ljust(capacity, b"\0")


def _route(n, site):
    return views.HAIR if n == 1 and site in views.FRINGES else site


def _capture(n, site, trace, tiles, atlas):
    # Tag independent role captures even for identical code or role names.
    # The aperture probe witnesses its full ordered capture and read list.
    if site == views.APERTURE:
        trace += repr((tiles, atlas)).encode()
    return bytes([n])+trace


def example():
    """Replayable positive control, with fixture-only monotonically numbered handles."""
    a, b = (views.synthetic(n, aperture=True) for n in (4, 1))
    spawn = tuple((p.device.samples, s) for p in (a, b) for s in sorted(p.spawn))
    modules = {**a.modules, **b.modules}
    early = {p.blobs[s] for p in (a, b) for s in p.spawn}
    events, handles, sites = [], {}, []
    for wave, keys in enumerate((early, modules.keys()-early)):
        for key in sorted(keys):
            handles[key] = len(events)+101
            events.append((EPOCH, len(events)+1, wave, key, handles[key]))
    seal = len(events)+1
    cuts, fees = _upload()
    lookup = EPOCH, seal+1, LUTS, cuts
    for p in (a, b):
        n = p.device.samples
        for s, trace in sorted(p.observed.items()):
            raw = p.blobs[_route(n, s)]
            capture = _capture(n, s, trace, p.tiles, p.atlas)
            sites.append((EPOCH, seal+len(sites)+2, n, s, handles[raw], capture, 0))
    segment = _pack(sorted(frozenset.union(*modules.values())), LIMIT)
    seed = _pack(sorted(early), 3*LIMIT)
    vx = tuple((EPOCH, raw, 11000) for raw in sorted(a.vx_cold | b.vx_cold))
    # Boundary fixture for a separate launch with a full upload slot free.
    # No measured speedup, change to the limits or overlap credit.
    fee = fees["serial_us"]
    launch = tuple((EPOCH, branch, (2000, 6000, cap-fee-1, cap-fee), (20000, 62000, cap+60000),
                    (330000, 800000, cap+800000), cap+810000, cap+820000,
                    (cap-1, cap, cap+60000+fee, cap+800000+fee, cap+810000+fee, cap+820000+fee))
                   for branch, cap in BRANCHES)
    return Joint(replace(DEVICE), a, b, a.capabilities | b.capabilities | LUT_CAPS, spawn, modules,
                 segment, seed, tuple(events), seal, lookup, tuple(sites), vx, 150000, launch)


def _cook(j):
    # Reconstruct this fixture's independent, immutable cook. Neither the
    # proposed union nor even two mutually consistent boots select the bytes.
    keys, spawn, roles, vx = {}, [], {}, set()
    for n, p in ((4, j.fixed), (1, j.floor)):
        rows = views.programs(n, aperture=True)
        raw = {s: repr(program).encode() for s, program in rows.items()}
        required = views.spawn_floor(n).union({("17A", "portal.eye"), views.APERTURE})
        if (p.blobs != raw or p.extras or p.spawn != required
                or p.capabilities != views.capabilities(n)
                or any(type(c) is not str for c in p.capabilities)):
            raise ValueError("control differs from the pinned aperture cook")
        # A smaller list and matching reads can be internally consistent.
        # Check the original workload even if both controls lost the same tile.
        if not identical(p.tiles, TILES) or not identical(p.atlas, ATLAS):
            raise ValueError("wrong portal capture owner, coverage or atlas read")
        for proof in p.field.values():
            # Full synthetic stage totals for this fixture, inclusive of G0,
            # G1, G2, G3 and stand-ins, on both sides of every shared key.
            if (not identical(proof.vertex, (4, 10, 8, 4, 0))
                    or not identical(proof.fragment, (4, 9, 16, 8, 0))):
                raise ValueError("foreign field reflection")
        keys[n] = raw
        # views.overlap checks each required minimum and profile membership.
        # Price every declared cold key, including any additional selections.
        if not all(map(views.blob, p.vx_cold)):
            raise ValueError("noncanonical cold descriptor")
        vx.update(p.vx_cold)
        spawn.extend((n, s) for s in sorted(required))
        for site in sorted(views.trace_sites(rows, n)):
            trace = repr(site).encode()
            if p.reference[site] != trace:
                raise ValueError("control capture belongs to another role")
            roles[n, site] = (raw[_route(n, site)], _capture(n, site, trace, p.tiles, p.atlas))
    if not identical(j.spawn, tuple(spawn)):
        raise ValueError("missing joint spawn dependency")
    early = {keys[n][s] for n, s in spawn}
    fixed, floor = (set(raw.values()) for raw in keys.values())
    planned = fixed | floor
    # Pre-consolidation aperture upper-bound stress control (42 4x, 34 1x, 31 shared -> 45 keys,
    # 0 spare). Canonical Honest WebGPU Core Uber-PSO consolidation reduces ML to 24 active / 34 union.
    if (len(fixed), len(floor), len(fixed & floor), len(planned)) != (42, 34, 31, 45):
        raise ValueError("unpriced change to aperture census")
    return planned, early, roles, vx


def _segments(j, planned, early):
    modules = {k: frozenset({b"shader:"+k}) for k in planned}
    if (type(j.modules) is not dict or j.modules != modules
            or any(not views.blob(k) or type(m) is not frozenset or not all(map(views.blob, m))
                   for k, m in j.modules.items())
            or any(not p.segment1 <= frozenset.union(*p.modules.values()) for p in (j.fixed, j.floor))
            or any(not views.blob(k) or m != modules[k]
                   for p in (j.fixed, j.floor) for k, m in p.modules.items())):
        raise ValueError("foreign or incomplete shader dependencies")
    bodies = sorted(frozenset.union(*modules.values()))
    if (type(j.segment1) is not bytes or j.segment1 != _pack(bodies, LIMIT)
            or type(j.seed) is not bytes or j.seed and j.seed != _pack(sorted(early), 3*LIMIT)):
        raise ValueError("incorrect framed modules, optional seed or slot padding")
    return sum(map(len, bodies))


def _replay(j, planned, early, roles):
    if (type(j.builds) is not tuple or len(j.builds) != len(planned)
            or type(j.seal) is not int or j.seal != len(j.builds)+1
            or type(j.sites) is not tuple or len(j.sites) != len(roles)):
        raise ValueError("missing creation, rebuild, bad seal or incomplete first use")
    handles, seen = {}, set()
    for i, event in enumerate(j.builds, 1):
        if type(event) is not tuple or len(event) != 5:
            raise ValueError("bad joint creation receipt")
        epoch, serial, wave, raw, handle = event
        if (not views.blob(raw) or raw not in planned or raw in seen
                or not identical((epoch, serial, wave), (EPOCH, i, int(i > len(early))))
                or (wave == 0) != (raw in early) or type(handle) is not int
                or handle <= 0 or handle in handles):
            raise ValueError("late, duplicate, reordered or aliased creation")
        handles[handle] = raw
        seen.add(raw)
    cuts, fees = _upload()
    if not identical(j.lookup, (EPOCH, j.seal+1, LUTS, cuts)):
        raise ValueError("missing or late lookup table upload")
    # Canonical order of CI probes. Each capture contains the ordered
    # workload for that original role. Never infer coverage from key count.
    for serial, (event, item) in enumerate(zip(j.sites, roles.items()), j.seal+2):
        (n, site), (raw, trace) = item
        if (type(event) is not tuple or len(event) != 7
                or not identical(event[:4], (EPOCH, serial, n, site))
                or type(event[4]) is not int or handles.get(event[4]) != raw
                or not identical(event[5:], (trace, 0))):
            raise ValueError("wrong first-use evidence or post-seal compile wait")
    return fees["serial_us"]


def _costs(j, vx, lut_us):
    if type(j.vx_cold) is not tuple or len(j.vx_cold) != len(vx):
        raise ValueError("incomplete cold VX trial")
    total = 0
    for record, key in zip(j.vx_cold, sorted(vx)):
        if (type(record) is not tuple or len(record) != 3 or not identical(record[:2], (EPOCH, key))
                or type(record[2]) is not int or record[2] <= 0):
            raise ValueError("wrong cold program or creation cost")
        total += record[2]
    if type(j.vx_us) is not int or not total <= j.vx_us <= 150000:
        raise ValueError("omitted serial work or exceeded cold VX limit")
    if type(j.launch) is not tuple or len(j.launch) != len(BRANCHES):
        raise ValueError("incomplete joint launch set")
    for trial, (branch, cap) in zip(j.launch, BRANCHES):
        if (type(trial) is not tuple or len(trial) != 8
                or not identical(trial[:2], (EPOCH, branch))):
            raise ValueError("missing joint launch branch")
        _, _, warm, r2, r3, stale, corrupt, charged = trial
        # R1 W0, full, p95 and upper confidence bound. Independently record W0, full
        # manifest (including W0) and playable for each cold path, as well
        # as stale and corrupt recovery. No end-to-end cold target inferred.
        for seq, length in ((warm, 4), (r2, 3), (r3, 3), ((stale,), 1), ((corrupt,), 1)):
            if (type(seq) is not tuple or len(seq) != length
                    or any(type(t) is not int or t <= 0 for t in seq)
                    or any(a > b for a, b in zip(seq, seq[1:]))):
                raise ValueError("wrong launch or cache recovery interval")
        # The lookup slot follows full creation and precedes the first draw
        # in every path. Pay once even after a failed cache import.
        base = (warm[2], warm[3], r2[-1], r3[-1], stale, corrupt)
        if not identical(charged, tuple(t+lut_us for t in base)):
            raise ValueError("missing or inconsistent pre-draw lookup charge")
        if charged[1] > cap:
            raise ValueError("joint warm launch over budget")
    return total


def audit(boot, *, device=None):
    """Return JSON-ready counts for this particular offline joint replay."""
    j = boot
    if device is None:
        device = DEVICE
    if (type(j) is not Joint or any(type(d) is not views.Device or any(
            not identical(getattr(d, k), getattr(DEVICE, k)) for k in views.Device.__dataclass_fields__)
            for d in (device, j.device))):
        raise ValueError("joint evidence on the selected device and build required")
    if (views.overlap(device, j.fixed, j.floor) != views.fixed.thermal.CAP
            or type(j.capabilities) is not frozenset or any(type(x) is not str for x in j.capabilities)
            or j.capabilities != views.capabilities(4) | views.capabilities(1) | LUT_CAPS):
        raise ValueError("incompatible cook or unsupported joint capabilities")
    planned, early, roles, vx = _cook(j)
    module_payload = _segments(j, planned, early)
    lut_us = _replay(j, planned, early, roles)
    total = _costs(j, vx, lut_us)
    return dict(distinct=len(planned), shared=len(j.fixed.modules.keys() & j.floor.modules.keys()),
                builds=len(j.builds), wave0=len(early), wave1=len(planned-early), sites=len(roles),
                module_bytes=len(j.segment1), seed_bytes=len(j.seed), module_payload=module_payload,
                descriptor_bytes=sum(map(len, planned)), vx_keys=len(vx), vx_us=j.vx_us,
                vx_creation_us=total, lut_us=lut_us, vertex=list(j.fixed.field[views.APERTURE].vertex),
                fragment=list(j.floor.field[views.APERTURE].fragment))


def _at(rows, index, value):
    return rows[:index]+(value,)+rows[index+1:]


class FloorBoot(unittest.TestCase):
    def setUp(self):
        self.j = example()

    def reject(self, **changes):
        self.assertRaises(ValueError, audit, replace(self.j, **changes))

    def test_joint_and_optional_seed(self):
        j = self.j
        self.assertEqual(audit(j, device=DEVICE),
                         dict(distinct=45, shared=31, builds=45, wave0=17, wave1=28,
                              sites=296, module_bytes=131072, seed_bytes=393216,
                              module_payload=8068, descriptor_bytes=7753, vx_keys=13,
                              vx_us=150000, vx_creation_us=143000, lut_us=12981,
                              vertex=[4, 10, 8, 4, 0], fragment=[4, 9, 16, 8, 0]))
        self.assertEqual(audit(replace(j, seed=b""))["seed_bytes"], 0)
        self.assertEqual([len(b.spawn) for b in (j.fixed, j.floor)], [11, 14])
        self.assertEqual(len(j.spawn), 25)
        self.assertEqual(len({e[4] for e in j.builds}), 45)
        self.assertEqual({e[4] for e in j.builds}, {s[4] for s in j.sites})

    def test_ui_pull_rejects_old_vertex_layout_and_seed(self):
        j = self.j
        key = views.programs(4, aperture=True)["17D", "ui"]
        old = replace(key, recipe="UI", buffers=("ui:24",), primitive="list/back")
        raw, stale = repr(key).encode(), repr(old).encode()
        self.assertEqual((key.recipe, key.buffers, key.primitive),
                         ("UI.pull24.xz", (), "strip/none"))
        keys, early, _, _ = _cook(j)
        self.assertIn(raw, early)
        self.assertEqual(len(keys | {stale}), 46)
        self.reject(seed=_pack(sorted((early-{raw}) | {stale}), len(j.seed)))
        for profile in ("fixed", "floor"):
            boot = getattr(j, profile)
            for name in ("ui", "map", "photo_panels"):
                role = ("17D", name)
                self.assertEqual(boot.blobs[role], raw)
                self.reject(**{profile: replace(boot, blobs={**boot.blobs, role: stale})})

    def test_two_successful_launches_do_not_establish_joint_evidence(self):
        j = self.j
        self.assertEqual(views.overlap(DEVICE, j.fixed, j.floor), 45)
        self.assertRaises(ValueError, audit, (j.fixed, j.floor))
        self.reject(builds=j.fixed.builds+j.floor.builds)
        self.reject(launch=j.fixed.launch_us)
        self.reject(vx_cold=j.fixed.vx_cold)
        self.reject(sites=())
        self.reject(floor=j.fixed)

    def test_profile_device_and_capabilities(self):
        j = self.j
        for change in (dict(samples=4.), dict(aperture=1), dict(driver=b"other"),
                       dict(build=b"old"), dict(adapter=bytearray(b"adapter"))):
            device = replace(DEVICE, **change)
            self.assertRaises(ValueError, audit, replace(j, device=device), device=device)
        self.reject(floor=replace(j.floor, device=replace(j.floor.device, samples=True)))
        for x in ("rg8+rgba8:render+filter1", "explicit4", *views.UI_XZ_CAPS):
            self.reject(capabilities=j.capabilities-{x})
        self.reject(capabilities=j.capabilities | {"fallback"})
        self.reject(spawn=j.spawn[:-1])
        self.reject(spawn=_at(j.spawn, 11, (True, j.spawn[11][1])))

    def test_lookup_formats_and_simultaneous_use(self):
        j = self.j
        self.reject(capabilities=j.fixed.capabilities | j.floor.capabilities)
        for cap in LUT_CAPS:
            for omitted in ("filter", "COPY_DST", "TEXTURE_BINDING"):
                reduced = j.capabilities-{cap} | {cap.replace(omitted, "")}
                self.reject(capabilities=reduced)
        for i, lut in enumerate(LUTS):
            for slot, value in ((1, LUTS[1-i][1]), (4, 4), (4, True), (5, 2)):
                altered = _at(LUTS, i, _at(lut, slot, value))
                self.reject(lookup=_at(j.lookup, 2, altered))

    def test_lookup_lease_before_first_draw(self):
        j = self.j
        self.assertEqual(preload(), dict(source=180224, mapped=290816, reserve=475136,
                                         serial_us=12981, distinct_traffic=1052672))
        self.assertEqual(j.lookup[3], (2038, 4073, 5581, 5981, 10981, 12981))
        self.reject(lookup=())
        self.reject(lookup=_at(j.lookup, 0, b"other"))
        self.reject(lookup=_at(j.lookup, 1, j.sites[0][1]))
        self.reject(sites=_at(j.sites, 0, _at(j.sites[0], 1, j.lookup[1])))
        for i, cut in enumerate(j.lookup[3]):
            self.reject(lookup=_at(j.lookup, 3, _at(j.lookup[3], i, cut-1)))

    def test_mutually_consistent_controls_cannot_select_the_cook(self):
        j = self.j
        key = j.fixed.blobs["17A", "probe_pack"]
        # Both controls consistently rebind a shared program to a new module.
        def swap(boot):
            return replace(boot, modules={**boot.modules, key: frozenset({b"other"})})
        a, b = swap(j.fixed), swap(j.floor)
        self.assertEqual(views.overlap(DEVICE, a, b), 45)
        self.reject(fixed=a, floor=b, modules={**a.modules, **b.modules})
        # The separate launch audits also accept equal-but-foreign traces.
        s = views.FRINGES[1]
        traces = {**j.floor.reference, s: j.floor.reference[views.HAIR]}
        b = replace(j.floor, reference=traces, observed=traces.copy())
        self.assertEqual(views.overlap(DEVICE, j.fixed, b), 45)
        self.reject(floor=b)
        # An in-budget signature mismatch on just one shared recipe still fails.
        b = j.floor
        proofs = {s: replace(p, vertex=(4, 9, 8, 4, 0)) for s, p in b.field.items()}
        self.reject(floor=replace(b, field=proofs))

    def test_module_bytes_and_padding(self):
        j = self.j
        self.reject(modules={})
        self.reject(modules={**j.modules, b"extra": frozenset({b"alias"})})
        self.reject(floor=replace(j.floor, segment1=j.floor.segment1 | {b"unknown"}))
        for name in ("segment1", "seed"):
            data = getattr(j, name)
            for bad in (data+b"\0", data[:-1], b"x"+data[1:], data[:-1]+b"x", bytearray(data)):
                self.reject(**{name: bad})
        self.reject(segment1=j.seed, seed=j.segment1)
        self.assertEqual(len(_pack([bytes(LIMIT-4)], LIMIT)), LIMIT)
        self.assertRaises(ValueError, _pack, [bytes(LIMIT-3)], LIMIT)

    def test_actual_creation_order_and_handles(self):
        j = self.j
        events = j.builds
        self.reject(seal=45)
        self.reject(seal=46.)
        self.reject(builds=events+(events[0],))
        self.reject(builds=events[:-1])
        for index, value in ((0, b"other"), (1, True), (2, False), (2, 1), (3, b"unknown"),
                             (3, events[1][3]), (4, events[1][4]), (4, 101.)):
            self.reject(builds=_at(events, 0, _at(events[0], index, value)))
        # Exactly 45 unique keys and 17 early events, but one required key delayed.
        bad = _at(events, 16, _at(events[16], 3, events[17][3]))
        self.reject(builds=_at(bad, 17, _at(events[17], 3, events[16][3])))

    def test_postseal_probes_including_both_fringes(self):
        rows = self.j.sites
        by_site = {row[2:4]: i for i, row in enumerate(rows)}
        self.assertEqual(len(by_site), 146+148+2)
        for n, site in ((4, ("17A", "probe_capture")), (1, views.AA[-1]),
                        (1, views.FRINGES[0]), (1, views.FRINGES[1])):
            i = by_site[n, site]
            self.reject(sites=rows[:i]+rows[i+1:])
        i = by_site[1, views.FRINGES[0]]
        hair = rows[by_site[1, views.HAIR]]
        self.assertEqual(rows[i][4], hair[4])
        for index, value in ((0, b"old"), (1, self.j.seal), (2, True), (3, views.HAIR),
                             (4, rows[by_site[4, views.FRINGES[0]]][4]), (5, hair[5]),
                             (6, 1), (6, False)):
            self.reject(sites=_at(rows, i, _at(rows[i], index, value)))

    def test_independent_aperture_inventory(self):
        j = self.j
        shortened = {}
        for name, p in (("fixed", j.fixed), ("floor", j.floor)):
            shortened[name] = replace(p, tiles=p.tiles[:1], atlas=p.atlas[:1])
            # Each alteration still has a valid local inventory and lease.
            foreign = _at(p.tiles, 0, _at(p.tiles[0], 1, 4))
            tap = _at(p.atlas[1], 4, (321.5, .5, 0.))
            for bad in (shortened[name], replace(p, tiles=foreign),
                        replace(p, atlas=p.atlas[::-1]), replace(p, atlas=(p.atlas[0], tap))):
                views.audit(p.device, bad)
                self.reject(**{name: bad})
            # A bare role tag no longer witnesses the two reads.
            aperture = p.device.samples, views.APERTURE
            i = next(i for i, row in enumerate(j.sites) if row[2:4] == aperture)
            tag = bytes([p.device.samples])+p.observed[views.APERTURE]
            self.reject(sites=_at(j.sites, i, _at(j.sites[i], 5, tag)))
        self.reject(**shortened)

    def test_serial_cold_trial(self):
        records = self.j.vx_cold
        self.reject(vx_cold=records[1:])
        for index, value in ((0, b"stale"), (1, records[1][1]), (2, True), (2, 0), (2, 18001)):
            self.reject(vx_cold=_at(records, 0, _at(records[0], index, value)))
        for total in (142999, 150001, 150000.):
            self.reject(vx_us=total)

    def test_exact_joint_cold_union(self):
        j = self.j
        extra = j.floor.blobs["17A", "probe_pack"]
        a = replace(j.fixed, vx_cold=j.fixed.vx_cold | {extra})
        b = replace(j.floor, vx_cold=j.floor.vx_cold | {extra})
        keys = sorted(a.vx_cold | b.vx_cold)
        self.assertEqual(len(keys), 14)
        self.reject(fixed=a)
        self.reject(floor=b)
        self.reject(floor=b, vx_cold=tuple((EPOCH, k, 11000) for k in keys))  # 154 ms
        paid = tuple((EPOCH, k, 10000) for k in keys)
        self.reject(vx_cold=paid)  # undeclared extra
        wrong = set(keys)-{extra} | {b.blobs["17A", "probe_capture"]}
        self.reject(floor=b, vx_cold=tuple((EPOCH, k, 10000) for k in sorted(wrong)))
        self.reject(floor=replace(b, vx_cold=j.floor.vx_cold | {memoryview(extra)}), vx_cold=paid)
        for fixed in (j.fixed, a):
            result = audit(replace(j, fixed=fixed, floor=b, vx_cold=paid))
            self.assertEqual((result["vx_keys"], result["vx_creation_us"]), (14, 140000))

    def test_each_joint_launch_and_recovery(self):
        trials = self.j.launch
        self.reject(launch=trials[:2])
        for index, value in ((0, b"old"), (1, "10k"), (2, (10, 11, 12, 11)),
                             (3, (1, 2, 1)), (4, (1, 1, True)), (5, 0), (6, None)):
            self.reject(launch=_at(trials, 0, _at(trials[0], index, value)))
        for i, value in enumerate(trials[0][-1]):
            bad = _at(trials[0], 7, _at(trials[0][-1], i, value-1))
            self.reject(launch=_at(trials, 0, bad))

    def test_lookup_cost_at_each_warm_ceiling(self):
        j = self.j
        for i, (_, cap) in enumerate(BRANCHES):
            path = j.launch[i]
            self.assertEqual(path[2][-1], cap-12981)
            self.assertEqual(path[-1][:2], (cap-1, cap))
            # No slack at the previous launch limit. Even one microsecond
            # less than the full reservation fails with a truthful charge.
            for upper in (cap, cap-12980):
                base = (2000, 6000, upper-1, upper)
                charged = (upper+12980, upper+12981)+path[-1][2:]
                bad = _at(_at(path, 2, base), 7, charged)
                with self.assertRaisesRegex(ValueError, "warm launch over budget"):
                    audit(replace(j, launch=_at(j.launch, i, bad)))

    def test_canonical_pso_consolidation_within_aperture_ceiling(self):
        # RT-09: Verify the pre-consolidation 45-key aperture control strictly upper-bounds
        # m7-capacity.md's canonical Honest WebGPU Core Uber-PSO manifest (45(51)/41/35/30;
        # ML 4x union 1x = 36 <= 45, +9 spare keys).
        cap_doc = (Path(__file__).resolve().parents[1] / "m7-capacity.md").read_text(encoding="utf-8")
        self.assertIn("| **Canonical Honest WebGPU Core Uber-PSO active** | **45** | **51** | **41** | **35** | **30** |", cap_doc)
        self.assertIn("| **Canonical Honest Uber-PSO thermal union (`ML 4× ∪ 1×`)** | **45** | **51** | **41** | **35** | **36** |", cap_doc)
        self.assertIn("`36 ≤ 45` (`+9` spare keys)", cap_doc)
        canonical_ml_union = 36
        aperture_ceiling = audit(self.j, device=DEVICE)["distinct"]
        self.assertEqual(aperture_ceiling, 45)
        self.assertEqual(aperture_ceiling - canonical_ml_union, 9)


if __name__ == "__main__":
    unittest.main()
