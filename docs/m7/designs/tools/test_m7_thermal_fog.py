"""S28/S32/S39/S98 joint transition control for V14b at 185b06b4.

Run python3 -ISB designs/tools/test_m7_thermal_fog.py. Models just the M6
3D grid and its two consumer families. No approval of a D2 atlas, the
signed BI5 correction, a mobile lookup path or a live tier switch.
"""
from dataclasses import dataclass, replace
from itertools import permutations, product
from math import isfinite, log
from pathlib import Path
from struct import pack
import sys
import unittest

if __package__:
    from . import m7_transfer as transfer, test_m7_thermal_fixed as fixed
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_thermal_fixed as fixed
    import m7_transfer as transfer


# src/vfx.rs Which::ALL. No grid lookup on either mask. A declaration
# of effects here explicitly requests all six colour forms and both masks.
COLORS = ("color", "sheet", "banded", "sheet_banded", "strip", "sheet_strip")
MASKS = ("mask", "sheet_mask")
FOG = ("inject", "integrate", "composite")
PLAIN = frozenset((*COLORS, *MASKS, "rain"))
TWINS = frozenset(k+".grid" for k in (*COLORS, "rain"))
GRID_BYTES = 2 * 128 * 72 * 64 * 8
ALL = ("fog", "effects", "rain")


@dataclass(frozen=True)
class Boot:
    tier: str
    epoch: int       # unique renderer instance, including on return
    include: int     # FroxelLookup revision in both shader families
    temporal: bool = True

    def __post_init__(self):
        if (self.tier not in ("DH", "DL", "MH", "ML")
                or type(self.temporal) is not bool
                or any(type(x) is not int or x <= 0 for x in (self.include, self.epoch))):
            raise ValueError("unknown build profile")

    def wants(self, declarations):
        # First merge the entire destination manifest. Looking only at
        # the previous tier or unioning already-expanded parts loses twins.
        demand = frozenset(declarations)
        if not demand <= set(ALL):
            raise ValueError("unknown warm part")
        keys = set()
        if "rain" in demand:
            keys.add("rain")
        if "effects" in demand:
            keys.update(COLORS, MASKS)
        if self.temporal and self.tier in ("DH", "DL") and "fog" in demand:
            keys.update(k+".grid" for k in tuple(keys) if k not in MASKS)
            keys.update(FOG)
        return frozenset(keys)

    def build(self, key):
        # Rebuild both full consumer modules on a shared-include edit,
        # including their plain entries. The producer has no such include.
        return self.tier, self.epoch, key, 0 if key in FOG else self.include

    def seal(self, declarations, completions, *, first_use=0):
        required = self.wants(declarations)
        if type(first_use) is not int or first_use != 0:
            raise ValueError("late creation")
        pending = set(required)
        builds = 0
        for row in completions:
            if (type(row) is not tuple or len(row) != 4 or type(row[2]) is not str
                    or row[2] not in required or not fixed.identical(row, self.build(row[2]))):
                raise ValueError("foreign or stale worker")
            # Preserve an earlier plain result if the worker supplies
            # both it and a missing twin. Bill both creation receipts.
            pending.discard(row[2])
            builds += 1
        if pending:
            raise ValueError("incomplete warm-up")
        return Seal(self, required), builds


@dataclass(frozen=True)
class Seal:
    boot: Boot
    keys: frozenset


@dataclass(frozen=True)
class View:
    # Allocator generations under one renderer lease, not handle addresses.
    epoch: int
    grid: int = 1
    sampler: int = 1
    shapes_sampler: int = 1
    sprite: int = 1
    ribbon: int = 1
    effects_ubo: int = 1
    scene: int = 1
    character: int = 1
    water: int = 1       # give even a 1x1 zero-depth stand-in its own ID
    fog_ubo: int = 1
    camera: bool = True
    air: bool = True
    mist: bool = True
    volume: bool = False
    underwater: bool = False
    lookups_off: bool = False

    def __post_init__(self):
        for name, field in self.__dataclass_fields__.items():
            value = getattr(self, name)
            if type(value) is not field.type or field.type is int and value <= 0:
                raise ValueError("invalid view source")


def trace(boot, view, ready):
    """Expected dependencies in a busy all-roles rehearsal, grouped by pass.

    The test forces all VFX forms over a sequence of representative draws.
    Track just the changed bindings and passes here. A missing camera
    disables the grid. It says nothing about other visibility decisions.
    """
    if type(view) is not View or view.epoch != boot.epoch:
        raise ValueError("foreign renderer")
    if type(ready) is not Seal or ready.boot != boot or not PLAIN <= ready.keys:
        raise ValueError("missing plain route")
    lit = (boot.tier in ("DH", "DL") and boot.temporal and view.camera and view.air
           and (view.mist or view.volume) and not view.underwater)
    lookup = lit and not view.lookups_off
    if lit and not set(FOG) <= ready.keys or lookup and not TWINS <= ready.keys:
        raise ValueError("first use or silent plain fallback")
    # Include the layout generation and independent sampler owners. G2
    # reads through the shapes sampler, G3 uses the composite's sampler.
    generation = boot.epoch, boot.include
    groups = []
    if lit:
        groups.append(("composite", (boot.epoch, view.fog_ubo, view.grid, view.sampler,
                                     view.scene, view.character, view.water)))
    if view.camera:
        buffers = (view.sprite, view.ribbon, view.effects_ubo, view.shapes_sampler)
        g2 = (generation, buffers, ("vertex", view.grid) if lookup else ())
        g3 = (generation, ("fragment", view.grid, view.sampler) if lookup else ())
        suffix = ".grid" if lookup else ""
        groups.extend((("effects", tuple(k+suffix for k in COLORS), g2, MASKS),
                       ("rain"+suffix, g3), ("beams",)))
    return tuple(groups)


def audit(boot, view, ready, observed):
    if not fixed.identical(observed, trace(boot, view, ready)):
        raise ValueError("wrong pass order, binding generation, mask or twin")


def peak(events):
    """Ordered allocate/read/fence/free events for independently billed grids.

    IDs are globally unique physical generations. Every accepted read gets
    its own completion ticket even when it aliases the previous view. An
    absent release keeps the whole grid charged across disable and reentry.
    """
    seen, grids, readers, issued = set(), set(), {}, set()
    maximum = 0
    for action, grid, ticket in events:
        if (type(grid) is not int or grid <= 0 or type(ticket) is not int
                or ticket < 0 or (ticket == 0) != (action in ("allocate", "free"))):
            raise ValueError("invalid physical receipt")
        if action == "allocate" and grid not in seen:
            seen.add(grid)
            grids.add(grid)
        elif action == "read" and grid in grids and ticket not in issued:
            issued.add(ticket)
            readers[ticket] = grid
        elif action == "fence" and readers.get(ticket) == grid:
            del readers[ticket]
        elif action == "free" and grid in grids and grid not in readers.values():
            grids.remove(grid)
        else:
            raise ValueError("stale grid, completion or premature release")
        maximum = max(maximum, len(grids))
    return maximum*GRID_BYTES, len(grids)*GRID_BYTES


def uploads(near, sun, sea, *, early_reader=False):
    """Compare M6 prepare/follow_sea writes with one deferred 48-byte write.

    Per isolated view. Compute and composite must see the same completed
    image as before. Do not defer an initial write across a reader.
    """
    if (type(early_reader) is not bool or any(type(x) is not float or not isfinite(x)
            for x in ((near, sun) if sea is None else (near, sun, sea)))
            or near <= 0 or not 0 <= sun <= 1):
        raise ValueError("invalid uniform")
    base = pack("<12f", 1, 120, log(120), 0, 1, sun, .4, 0, near, 0, 0, 0)
    reference = (base,)
    if sea is not None:
        reference += (base[:36] + pack("<3f", sea, 1, 0),)
    final = pack("<12f", 1, 120, log(120), 0, 1, sun, .4, 0, near,
                 0 if sea is None else sea, float(sea is not None), 0)
    return reference, reference if early_reader else (final,)


def differences(off, on):
    """Packed RGBA8 readbacks. Count brighter/dimmer pixels independently."""
    if (type(off) is not bytes or type(on) is not bytes or not off
            or len(off) % 4 or len(off) != len(on)):
        raise ValueError("incomplete readback")
    bright = dark = 0
    for i in range(0, len(on), 4):
        # Rust counterpart: i16::from(on[c]) - i16::from(off[c]).
        delta = tuple(on[c] - off[c] for c in range(i, i+3))
        bright += max(delta) >= 3
        dark += min(delta) <= -3
    return bright, dark


def rain(open_pair, roof_pair):
    """V14b no-splash rain only. Matched on/off captures, separate roof run."""
    if (type(open_pair) is not tuple or type(roof_pair) is not tuple
            or len(open_pair) != 2 or len(roof_pair) != 2):
        raise ValueError("missing paired captures")
    brighter, darker = differences(*open_pair)
    front = differences(*roof_pair)
    if len(open_pair[0]) != len(roof_pair[0]) or brighter <= 20 or darker or front != (0, 0):
        raise ValueError("rain regression")
    return brighter


class ThermalFog(unittest.TestCase):
    def test_split_manifest_and_return_after_no_grid(self):
        for order in permutations(ALL):
            desktop = Boot("DH", 1, 1)
            # A worker handling each part in isolation never sees both.
            isolated = frozenset.union(*(desktop.wants((k,)) for k in order))
            self.assertEqual(desktop.wants(order)-isolated, TWINS)
            with self.assertRaisesRegex(ValueError, "incomplete"):
                desktop.seal(order, map(desktop.build, isolated))
            for phone, target in product(("MH", "ML"), ("DH", "DL")):
                middle, back = Boot(phone, 2, 1), Boot(target, 3, 1)
                plain, count = middle.seal(order, map(middle.build, PLAIN))
                self.assertEqual((plain.keys, count), (PLAIN, 9))
                self.assertEqual(trace(middle, View(2), plain), trace(middle, View(2, air=False), plain))
                self.assertEqual(back.wants(order)-plain.keys, TWINS.union(FOG))
                self.assertRaises(ValueError, back.seal, order, map(back.build, plain.keys))
                ready, built = back.seal(order, map(back.build, ("rain", *PLAIN, *FOG, *TWINS)))
                self.assertEqual((len(ready.keys), built), (19, 20))
                self.assertEqual(tuple(p[0] for p in trace(back, View(3), ready)),
                                 ("composite", "effects", "rain.grid", "beams"))
                self.assertRaises(ValueError, back.seal, order, map(desktop.build, ready.keys))
                self.assertRaises(ValueError, back.seal, order, map(back.build, ready.keys), first_use=1)
                self.assertRaises(ValueError, trace, desktop, View(1), ready)
                self.assertRaises(ValueError, trace, back, View(3), plain)
                self.assertRaises(ValueError, trace, back, View(1), ready)
        self.assertEqual(Boot("DL", 7, 1, False).wants(ALL), PLAIN)
        # Fixed M7 ML keeps plain pre-resolve weather at both sites.
        ml = fixed.programs(4, compact=True)
        self.assertEqual(fixed.audit(ml, 4, compact=True), 45)
        for bucket, view in (("17A", "portal"), ("17C", "main")):
            self.assertEqual(ml[bucket, view+".weather"], ml[bucket, view+".inland"])

    def test_shared_include_and_buffer_lifetime(self):
        boot = Boot("DL", 3, 4)
        ready, _ = boot.seal(ALL, map(boot.build, boot.wants(ALL)))
        old = replace(boot, include=3)
        current = View(boot.epoch)
        self.assertRaises(ValueError, trace, old, current, ready)
        for stale in ready.keys-set(FOG):
            builds = tuple((old if k == stale else boot).build(k) for k in ready.keys)
            self.assertRaises(ValueError, boot.seal, ALL, builds)
        on = trace(boot, current, ready)
        for field in ("sampler", "shapes_sampler", "sprite", "ribbon", "effects_ubo",
                      "grid", "scene", "character", "water", "fog_ubo"):
            new = replace(current, **{field: 2})
            self.assertRaises(ValueError, audit, boot, new, ready, on)
        changed = trace(boot, replace(current, sampler=2), ready)
        self.assertEqual([a != b for a, b in zip(on, changed)], [True, False, True, False])
        self.assertRaises(ValueError, audit, boot, current, ready, on[::-1])
        off = trace(boot, replace(current, lookups_off=True), ready)
        self.assertEqual(off[0], on[0])
        self.assertEqual(off[1][-1], on[1][-1])
        self.assertEqual(off[2][0], "rain")
        self.assertRaises(ValueError, audit, boot, current, ready, off)
        self.assertEqual(trace(boot, replace(current, mist=False, volume=True), ready), on)
        for v in (replace(current, mist=False), replace(current, air=False),
                  replace(current, underwater=True), replace(current, camera=False)):
            bypass = trace(boot, v, ready)
            self.assertNotIn("composite", [p[0] for p in bypass])
            if v.camera:
                self.assertEqual(bypass, off[1:])
        for k in TWINS:
            self.assertRaises(ValueError, trace, boot, current, replace(ready, keys=ready.keys-{k}))

    def test_retained_while_disabled_and_across_return(self):
        old = (("allocate", 1, 0), ("read", 1, 9), ("read", 1, 10), ("fence", 1, 10))
        self.assertEqual(peak(old), (9437184, 9437184))
        for wrong in (("free", 1, 0), ("fence", 2, 9), ("read", 1, 10), ("fence", 1, 10)):
            self.assertRaises(ValueError, peak, old+(wrong,))
        for alloc in (("allocate", 2, 0), ("allocate", 3, 0)):
            drain = (("fence", 1, 9), ("free", 1, 0))
            self.assertEqual(peak(old+(alloc,)+drain), (18874368, 9437184))
            self.assertEqual(peak(old+drain+(alloc,)), (9437184, 9437184))
            self.assertRaises(ValueError, peak, old+drain+(("allocate", 1, 0),))

    def test_retained_bytes_against_transfer_calendar(self):
        # Separate pressure injection only. Neither phone builds a grid.
        # Hold the named extra bytes through BOTH loading and settlement.
        jobs = transfer.timeline()
        receipts = transfer.example_releases(jobs)
        pending = (("allocate", 1, 0), ("read", 1, 1))
        for events, fit, margin, comfortable in (
                ((), 72, 9344742, 72), (pending, 68, -92442, 66),
                (pending+(("allocate", 2, 0),), 60, -9529626, 60)):
            _, held = peak(events)
            result = transfer.assess(jobs, receipts, drains=transfer.example_drains(), extra=held)
            load = result["loading"]
            self.assertEqual((load["eligible"], load["fit"], load["margin"]), (72, fit, margin))
            self.assertEqual(result["settled"]["comfortable"], comfortable)

    def test_coalesce_only_after_sea_choice(self):
        for sea in (None, 0., -0., 3., -4.5):
            before, after = uploads(.05, .875, sea)
            self.assertEqual(before[-1], after[-1])
            self.assertEqual(sum(map(len, before)), 48 if sea is None else 96)
            self.assertEqual(sum(map(len, after)), 48)
            self.assertEqual(uploads(.05, .875, sea, early_reader=True), (before, before))

    def test_all_channel_pairs_and_threshold_direction(self):
        false_bright = []
        for a, b in product(range(256), repeat=2):
            old, new = bytes((a, 0, 0, 0)), bytes((b, 0, 0, 255))
            counts = differences(old, new)
            self.assertEqual(counts, (b >= a+3, a >= b+3))
            if b >= min(255, a+3) and not counts[0]:
                false_bright.append((a, b))
        self.assertEqual(false_bright, [(253, 255), (254, 255), (255, 255)])
        for a, expected in ((252, (1, 0)), (254, (0, 0)), (255, (0, 0))):
            self.assertEqual(differences(bytes([a])*4, b"\xff"*4), expected)
        self.assertEqual(differences(bytes((1, 8, 1, 0)), bytes((6, 2, 9, 0))), (1, 1))

    def test_rain_open_and_three_metre_roof(self):
        # Synthetic 13 m wall, 4-10 m halo. Every roofed survivor is
        # nearer than the halo. An unchanged white channel counted both
        # ways in the old saturating_add(3) test.
        dim = bytes((252, 255, 0, 255))
        lit = bytes((255, 255, 0, 255))
        roof = (lit*21, lit*21)
        exposed = (dim*21, lit*21)
        self.assertEqual(rain(exposed, roof), 21)
        self.assertRaises(ValueError, rain, (dim*21, lit*20+dim), roof)
        self.assertRaises(ValueError, rain, exposed, exposed)
        self.assertRaises(ValueError, rain, exposed, (lit*21, lit*20+dim))
        self.assertRaises(ValueError, rain, exposed, (lit*20, lit*20))
        self.assertRaises(ValueError, differences, dim, lit[:-1])


if __name__ == "__main__":
    unittest.main()
