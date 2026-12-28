"""Conditional ML descriptor census for the two §7.2 thermal controls.

The published 31+15 and 35+15 fixtures are incomplete. Reserve every
unrelated descriptor separately. Model only four proposed pairs per
profile. The shader recipes here specify common generated entry points,
not observed shipping modules or a device parity result.
"""
from itertools import product
from struct import pack, unpack, unpack_from
from typing import NamedTuple
import unittest


CAP = 45
D32 = "Depth32Float"
PAIRS = (("wl4_near", "wl4_far"), ("d4", "bmt"),
         ("impostor", "vx_cutout"), ("cover", "vx_sharp"))
ROLES = tuple(role for pair in PAIRS for role in pair)
SIDECAR_BYTES = 1280 * 590 * 2  # R16F logical. Excludes backing, views and all readers.

# Required state of each source draw, independent of the shader pairing.
# No topology conversion, new indices, change in facing or draw reordering.
# Columns specify topology, strip index, culling, depth write and blending.
STATE = {
    "wl4_near": ("strip", "u16", "back", True, False),
    "wl4_far": ("strip", "u16", "back", True, False),
    "d4": ("list", None, "back", True, False),
    "bmt": ("list", None, "back", True, False),
    "impostor": ("list", None, "none", True, False),
    "vx_cutout": ("list", None, "none", True, False),
    "cover": ("list", None, "none", False, True),
    "vx_sharp": ("list", None, "none", False, True),
}

# Shader branches are draw-uniform. Keep original draw and primitive order,
# dither, gradients and material operations. Each row is one common layout
# within a pair only. Rebind compatible data per draw, never add a fifth
# storage buffer. Validate every neutral resource as well as the live ones.
LAYOUTS = (
    ("world", "draw", "instance+material+raw_static_words", "environment"),
    ("character", "draw", "instance+material+raw_output_or_rig+bmt_vertex_texture", "character_maps"),
    ("masked", "draw", "instance+raw_geometry", "sheet+coverage_sampler"),
    ("premultiplied", "draw", "sprite_words", "sheet+cover_sampler"),
)


class Descriptor(NamedTuple):
    shader_recipe: tuple
    entries: tuple
    layout: tuple
    vertex_buffers: tuple
    primitive: tuple
    depth: tuple
    multisample: tuple
    targets: tuple
    features: tuple


def descriptor(role, samples, *, shared, sidecar=True):
    """Return an immutable model key. The draw selector is data, never a specialization."""
    if (type(role) is not str or role not in ROLES or type(samples) is not int or samples not in (1, 4)
            or type(shared) is not bool or type(sidecar) is not bool):
        raise ValueError("unknown draw or sample count")
    family = ROLES.index(role) // 2
    # WL4 is restricted to U16 strips. List fallback, a changed cull mode,
    # new texture kind or blend split must be counted as additional keys.
    topology, strip, cull, writes, covering = STATE[role]
    primitive = topology, strip, "ccw", cull
    fixed = {"wl4_near": ((12, "Sint16x4", "Unorm16x2"),),
             "wl4_far": ((8, "Uint32x2"),)}
    buffers = () if shared else fixed.get(role, ())
    recipe = PAIRS[family] if shared else (role,)
    # Only a covering 17C material that matches sharp sprites on ties and
    # writes world share can use this pair. Exclude ordinary glass, water,
    # precipitation and mixed/additive effects. Keep both original draws.
    compare = "greater_equal" if covering else "greater"
    blend = ("add", "one", "one_minus_src_alpha") if covering else None
    if samples == 4:
        targets = (("RGBA16Float", "rgba", blend),)
        features = ()
    else:
        targets = (("RG11B10Float", "rgb", blend),)
        features = ("RG11B10UFLOAT_RENDERABLE",)
        if sidecar:
            # Independent MRT experiment only. D17's single-target mask
            # pairing does not qualify this path. Prove the red output and
            # factor separately or charge an independent mask run.
            share = ("add", "one", "one_minus_src") if covering else None
            targets += (("R16Float", "r", share),)
            features += ("INDEPENDENT_BLEND",)
    return Descriptor(recipe, ("vs_main", "fs_main"), LAYOUTS[family], buffers, primitive,
                      (D32, compare, writes, "no_stencil", 0),
                      (samples, 0xffffffff, False), targets, features)


def manifest(*, optional=True, shared=True, published=False, extras=(),
             sidecar=True, alpha_live=True):
    """One entry per reachable role. The published subsets are negative controls.

    'optional' selects the 35-key start with meter, C6 and D6 probe.
    In both cases reserve all other opaque keys one-for-one, including
    terrain patches, grass, hulls, the two original 4x hair keys, soft
    composite, other transparencies, UI/post, compute and SMAA edge.
    """
    if not all(type(x) is bool for x in (optional, shared, published, sidecar, alpha_live)):
        raise ValueError("invalid profile switch")
    if type(extras) is not tuple or any(type(label) is not str or not label for label in extras):
        raise ValueError("invalid descriptor reservation")
    if alpha_live and not sidecar:
        raise ValueError("a live world-share reader requires an exact alpha path")
    fixed = ["L6", "P03", "soft_mrt", "escape"]
    fixed += ["17A_%d" % i for i in range(7)] + ["17D_%d" % i for i in range(4)]
    if optional:
        fixed += ["meter_flare", "C6_crop", "C6_reader_4", "D6_probe"]
    if not published:
        fixed += ["hair_strict_4", "hair_masked_1"]
        if optional:
            fixed.append("C6_reader_1")
    rows = {name: ("reserved", name) for name in fixed}
    for samples in (4, 1):
        other = ["terrain", "grass", "hull", "soft_composite", "17C_other_a", "17C_other_b"]
        other += ["B14", "hair_equal"] if samples == 4 else ["SMAA_edge"]
        for name in other:
            rows[name, samples] = ("reserved", name, samples)
        for name in ROLES:
            rows[name, samples] = descriptor(name, samples, shared=shared, sidecar=sidecar)
    # Additional distinct immutable descriptors must each be paid even
    # if two sites give them the same human-readable label.
    for i, label in enumerate(extras):
        rows["extra", i] = ("extra", i, label)
    return rows


def census(**options):
    return len(set(manifest(**options).values()))


def pull_static(raw, index, far):
    """Shared vertex_index reader. The draw supplies the tier and word base."""
    if type(far) is not bool or type(raw) not in (bytes, bytearray, memoryview):
        raise ValueError("invalid tier or storage")
    raw = memoryview(raw)
    stride = 2 if far else 3
    if (type(index) is not int or not 0 <= index < 0xffff or not raw.c_contiguous
            or raw.nbytes > 128*1024*1024 or raw.nbytes % (4 * stride)):
        raise ValueError("invalid ML strip vertex")
    if (index + 1) * stride * 4 > raw.nbytes:
        raise ValueError("vertex outside bound range")
    a, b = unpack_from("<II", raw, index * stride * 4)
    if far:
        return (a & 2047, (a >> 11) & 1023, a >> 21, b & 65535,
                ((b >> 16) & 255) / 255, (b >> 24) / 255)
    c, = unpack_from("<I", raw, index * stride * 4 + 8)
    def signed(x):
        return ((x & 65535) ^ 32768) - 32768
    return signed(a), signed(a >> 16), signed(b), b >> 16, (c & 65535) / 65535, (c >> 16) / 65535


class ThermalKeys(unittest.TestCase):
    def test_published_failures_and_additional_coverage(self):
        for optional, original, final in ((False, 46, 40), (True, 50, 45)):
            self.assertEqual(census(optional=optional, shared=False, published=True), original)
            self.assertGreater(original, CAP)
            self.assertEqual(census(optional=optional, published=True), original - 8)
            rows = manifest(optional=optional)
            self.assertEqual(len(rows), final + 8)
            self.assertEqual(census(optional=optional), final)
            for samples, (a, b) in product((1, 4), PAIRS):
                self.assertEqual(rows[a, samples], rows[b, samples])
                self.assertNotEqual(rows[a, samples], rows[b, 5 - samples])
        self.assertGreater(census(extras=("SMAA_weights",)), CAP)
        self.assertEqual(census(extras=("eye_split", "eye_split")), 47)
        for extra in ("AA", ("",), (True,)):
            with self.assertRaises(ValueError):
                census(extras=extra)

    def test_original_draw_routes_and_all_immutable_state_survive(self):
        reference = manifest(shared=False)
        candidate = manifest()
        self.assertEqual(reference.keys(), candidate.keys())
        for route, original in reference.items():
            trial = candidate[route]
            if not isinstance(original, Descriptor):
                self.assertEqual(original, trial)
                continue
            role, samples = route
            self.assertIn(role, trial.shader_recipe)
            self.assertEqual(original.multisample[0], samples)
            # Only the module recipe and WL4 vertex fetch can change.
            self.assertEqual(original._replace(shader_recipe=trial.shader_recipe,
                                               vertex_buffers=()), trial)
            self.assertEqual(bool(original.vertex_buffers), role.startswith("wl4_"))
        with self.assertRaises(ValueError):
            census(alpha_live=0, sidecar=False)
        with self.assertRaises(ValueError):
            descriptor("bmt", True, shared=True)

    def test_uniform_mode_cannot_repair_fixed_state(self):
        rows = manifest()
        key = rows["wl4_near", 4]
        for field, changed in (
                ("shader_recipe", ("another_module",)), ("entries", ("vs_main", "other")),
                ("layout", LAYOUTS[1]), ("vertex_buffers", ((8, "Uint32x2"),)),
                ("primitive", ("list", None, "ccw", "back")),
                ("depth", (D32, "equal", False, "no_stencil", 0)),
                ("multisample", (4, 0xffffffff, True)),
                ("targets", (("RGBA16Float", "rgb", None),)), ("features", ("F16",))):
            candidate = rows.copy()
            candidate["wl4_far", 4] = key._replace(**{field: changed})
            self.assertEqual(len(set(candidate.values())), CAP + 1)
        self.assertNotEqual(rows["B14", 4], rows["hair_equal", 4])
        self.assertNotEqual(rows["hair_strict_4"], rows["hair_masked_1"])

    def test_pulled_words_preserve_original_fields(self):
        near = [(-32768, 0, 32767, -1, 65535, 0), (5, -9, 1, -32768, 1, 32768)]
        raw = b"".join(pack("<hhhhHH", *v) for v in near)
        for i, (x, y, z, n, u, v) in enumerate(near):
            self.assertEqual(pull_static(raw, i, False), (x, y, z, n & 65535, u/65535, v/65535))
        far = [(2047, 0, 2047, 65535, 0, 255), (0, 1023, 1, 32768, 123, 45)]
        raw = b"".join(pack("<II", x | y << 11 | z << 21, n | u << 16 | v << 24)
                       for x, y, z, n, u, v in far)
        for i, (x, y, z, n, u, v) in enumerate(far):
            self.assertEqual(pull_static(raw, i, True), (x, y, z, n, u/255, v/255))
            self.assertEqual(pull_static(memoryview(raw).cast("I"), i, True), pull_static(raw, i, True))
        for bad in (-1, 2, 65535, False):
            with self.assertRaises(ValueError):
                pull_static(raw, bad, True)
        for bad in (raw[:-1], memoryview(raw)[::2], [0]*8):
            with self.assertRaises(ValueError):
                pull_static(bad, 0, True)
        # The U16 strip restart value is forbidden even inside a large binding.
        slab = raw * 32768
        self.assertEqual(pull_static(slab, 65534, True), pull_static(raw, 0, True))
        with self.assertRaises(ValueError):
            pull_static(slab, 65535, True)

    def test_sharp_pair_rejects_depth_and_mask_splits(self):
        rows = manifest()
        for samples in (1, 4):
            key = rows["vx_sharp", samples]
            self.assertEqual(key.depth, ("Depth32Float", "greater_equal", False, "no_stencil", 0))
            rows["cover", samples] = key._replace(depth=(D32, "greater", False, "no_stencil", 0))
        self.assertEqual(len(set(rows.values())), CAP + 2)
        self.assertEqual(census(extras=("independent_mask_1",)), CAP + 1)
        # A black additive or mixed draw can leave more RGB than covering
        # over while increasing the share by the full original opacity.
        opacity, old = .5, .25
        for additive in (.5, 1.):
            weight = opacity * (1-additive)
            self.assertNotEqual(1-weight, 1-opacity)
            self.assertNotEqual(weight + old*(1-weight), opacity + old*(1-opacity))

    def test_half_share_and_original_coverage_are_independent(self):
        with self.assertRaises(ValueError):
            census(sidecar=False)
        self.assertEqual(SIDECAR_BYTES, 1510400)
        # Compare each profile to its own input coverage. No claim of 1x
        # matching 4x. Preserve the producer mask, depth and draw order.
        def half(x):
            return unpack("<e", pack("<e", x))[0]
        for samples in (1, 4):
            key = descriptor("cover", samples, shared=True)
            self.assertFalse(key.multisample[2])
            self.assertEqual(key.targets[-1][0], "R16Float" if samples == 1 else "RGBA16Float")
            for mask, alpha in product(range(1 << samples), (0, .05, .5, .85, 1)):
                old = half(.375)
                reference = [half(alpha + old * (1-alpha)) if mask & (1 << s) else old
                             for s in range(samples)]
                actual = [old] * samples
                for s in range(samples):
                    if mask >> s & 1:
                        red = alpha
                        factor = {"one_minus_src": red, "one_minus_src_alpha": alpha}
                        actual[s] = half(red + (1-factor[key.targets[-1][2][-1]]) * actual[s])
                self.assertEqual(actual, reference)


if __name__ == "__main__":
    unittest.main()
