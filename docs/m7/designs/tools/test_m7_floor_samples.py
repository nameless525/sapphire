"""ML spatial AA at the thermal floor. Run python3 -ISB designs/tools/test_m7_floor_samples.py.

Compare two 1x paths with the SAME 896x413 image and check bloom leases at
all three scales. This CPU oracle checks support, not the SMAA or film kernels.
"""
from array import array
from fractions import Fraction
from pathlib import Path
import sys
import unittest

if sys.flags.isolated and not __package__:
    sys.path.append(str(Path(__file__).resolve().parent))
if __package__:
    from . import test_m7_graphics_graph as graph, test_m7_post as post
    from . import test_m7_thermal_steps as steps, test_m7_thermal_views as views
else:
    import test_m7_graphics_graph as graph
    import test_m7_post as post
    import test_m7_thermal_steps as steps
    import test_m7_thermal_views as views


NATIVE = (1280, 590)
ACTIVE = (896, 413)
SCRATCH = (896, 416)
SAMPLED = "ShaderRead|RenderTarget"
FORMATS = (("color", "RGBA16Float"), ("depth", "Depth32Float"),
           ("edges", "RG8Unorm"), ("weights", "RGBA8Unorm"))
metal = views.fixed.h.metal


def planes():
    """Separate minimum 16 KiB page charges. No estimate for allocator padding."""
    w, h = SCRATCH
    return {name: views.fixed.h.ml.pages(w*h*metal.UNITS[fmt])*metal.PAGE
            for name, fmt in FORMATS}


def descriptor(name, fmt):
    # Same field order and canonical decimal strings as the Metal survey.
    w, h = NATIVE if name == "neighborhood" else SCRATCH
    usage = "RenderTarget" if name == "depth" else SAMPLED
    return ("2D", fmt, str(w), str(h), "1", "1", "1", "1", usage, "Private")


def check_targets(rows):
    expected = tuple(descriptor(*item) for item in FORMATS + (("neighborhood", "RGBA16Float"),))
    if not views.fixed.identical(rows, expected):
        raise ValueError("wrong physical extent, format, use or sample topology")


def camera(attempt, yaw, readers):
    """One Q22 pure yaw fixture. All dependent crops and patches use one pose.

    Yaw is a signed display-only increment in thousandths of a degree. The
    final view reads a fixed eye, common origin and one mapping generation.
    A crop may use a subprojection derived from that exact parent view.
    """
    if not post.valid_attempt(attempt) or type(yaw) is not int or abs(yaw) > 3000:
        raise ValueError("invalid display sample")
    pose = (attempt, 7, (0, 0, 0), yaw, ACTIVE)
    stages = ("P03", "crop", "main", "neighborhood", "meter", "bloom", "grade")
    if not views.fixed.identical(readers, tuple((name, pose) for name in stages)):
        raise ValueError("stale, translated or inconsistent parent view")


def footprint(index, count, axis, allocation, quarter=0, *, source=ACTIVE):
    """Tap in logical pixel space, shifted by quarter texels for search probes.

    Derive both neighbors BEFORE converting to normalized coordinates. Each
    textureLoad uses its own physical extent. Never rely on edge addressing
    at the unused rows. Preserve the same ordered f32 interpolation weights.
    """
    active = source[axis]
    span = allocation[axis]
    if not 0 <= index < count or active > span:
        raise ValueError("invalid extent or sample")
    denominator = 4*count
    numerator = (4*index+2)*active + (quarter-2)*count
    value = max(0, min(numerator, (active-1)*denominator))
    lo, residue = divmod(value, denominator)
    return lo, min(lo+1, active-1), post.f32(residue/denominator)


def grid(size):
    """D17 integer texel loads, not bilinear taps or rounded centers."""
    w, h = size
    return [((2*x+1)*w//128, (2*y+1)*h//128) for y in range(64) for x in range(64)]


def flare_uv(u, v):
    # M6 rejects a disc tap outside the logical screen before sampler clamping.
    if not (0 <= u <= 1 and 0 <= v <= 1):
        return None
    half = Fraction(1, 2)
    return tuple(min(n-half, max(half, t*n))/span
                 for t, n, span in zip((u, v), ACTIVE, NATIVE))


def chain(eye):
    # A complete clear (including the border) starts every output. The
    # 1x main includes both ordered VX projections. No 4x resolve operation.
    color, edges, weights, area, search = map(
        graph.tex, ("color", "edges", "weights", "area", "search"))
    # The last portal sample reads atlas generation 1. Bloom takes a
    # fresh lease, fully clearing each physical mip before the active draw.
    bloom = tuple(("atlas", 2, i) for i in range(4))
    scene = graph.tex("P03") + graph.tex("crop") + graph.ATLAS
    passes = [
        graph.Pass("main", scene, color, discard=graph.tex("depth")),
        graph.Pass("edges", color, edges),
        graph.Pass("weights", edges + area + search, weights),
        graph.Pass("neighborhood", color + weights, graph.IMAGE),
        *graph.meter(graph.COPIES, eye=eye)[:-1],
        *(graph.Pass("M"+str(i), bloom[i-1:i] if i else graph.IMAGE, bloom[i:i+1])
          for i in range(4)),
        graph.Pass("grade", graph.IMAGE + bloom, graph.OUT),
    ]
    return passes, scene + area + search + graph.PREV


def check_chain(passes, *, eye):
    expected, inputs = chain(eye)
    live = graph.compile_passes(passes, graph.OUT, initialized=inputs)
    if live != [p.name for p in expected] or any(
            type(p) is not graph.Pass or not views.fixed.identical(tuple(p), tuple(q))
            for p, q in zip(passes, expected)) or len(passes) != len(expected):
        raise ValueError("wrong linear source, dependency or transfer order")


class FloorSamples(unittest.TestCase):
    def test_signed_targets_and_floor(self):
        self.assertEqual(planes(), dict(color=2981888, depth=1490944, edges=753664, weights=1490944))
        self.assertEqual(sum(planes().values()), 6717440)
        self.assertEqual(steps.NATIVE, NATIVE)
        for rung in range(4):
            for reserve in (False, True) if rung >= 2 else (False,):
                logical, scissor, uv = steps.viewport(steps.Policy(rung, reserve))
                self.assertEqual((logical, scissor) == (ACTIVE, SCRATCH), reserve)
                if reserve:
                    self.assertEqual(tuple(zip(flare_uv(0, 0), flare_uv(1, 1))), uv)
        self.assertEqual(ACTIVE[0]*NATIVE[1], ACTIVE[1]*NATIVE[0])
        self.assertNotEqual(SCRATCH[0]*NATIVE[1], SCRATCH[1]*NATIVE[0])
        rows = views.programs(1, aperture=True)
        main = rows["17B", "main.hero"]
        self.assertEqual((main.samples, main.targets[0][0], main.depth[0]),
                         (1, FORMATS[0][1], FORMATS[1][1]))
        for site, fmt in zip(views.AA, ("RG8Unorm", "RGBA8Unorm", "RGBA16Float")):
            key = rows[site]
            self.assertEqual((key.samples, key.targets, key.depth), (1, ((fmt, "rgba", None),), ()))
        survey = metal.survey(metal.checked(metal.HERE/"apple_m5.csv", metal.PINS["apple_m5.csv"]))
        output = descriptor("neighborhood", "RGBA16Float")
        self.assertEqual(survey["ml_rgba16_resolve"].descriptor, output)
        for name, fmt in FORMATS:
            item = descriptor(name, fmt)
            self.assertNotEqual(item, output)
            self.assertNotIn(item, [s.descriptor for s in survey.values()])
        rows = tuple(descriptor(*item) for item in FORMATS) + (survey["ml_rgba16_resolve"].descriptor,)
        check_targets(rows)
        for i, row in enumerate(rows):
            for field, value in ((0, "2DMultisample"), (1, "RG11B10Float"), (3, "413"),
                                 (6, "4"), (7, "4"), (8, SAMPLED+"|CopySrc"), (9, "Memoryless")):
                bad = row[:field]+(value,)+row[field+1:]
                self.assertRaises(ValueError, check_targets, rows[:i]+(bad,)+rows[i+1:])

    def test_q22_final_projection_and_receipt(self):
        key = (2, 4, "game", 91)
        pose = (key, 7, (0, 0, 0), 3000, ACTIVE)
        readers = tuple((name, pose) for name in
                        ("P03", "crop", "main", "neighborhood", "meter", "bloom", "grade"))
        camera(key, 3000, readers)
        self.assertRaises(ValueError, camera, key, 3001, readers)
        for i, (name, _) in enumerate(readers):
            for field, value in enumerate(((2, 4, "game", 90), 8, (1, 0, 0), 0, SCRATCH)):
                bad = pose[:field]+(value,)+pose[field+1:]
                mixed = readers[:i]+((name, bad),)+readers[i+1:]
                self.assertRaises(ValueError, camera, key, 3000, mixed)
        # A forward point, 90-degree vertical FOV and a pure rotation with
        # tan(theta/2)=1/40 (about 2.864 degrees). The scissor is not a lens.
        def project(size):
            w, h = size
            return Fraction(w, 2)-Fraction(h*80, 2*1599)
        self.assertEqual(project(ACTIVE)*10, project(NATIVE)*7)
        self.assertGreater(abs(project(ACTIVE)-project(SCRATCH)), Fraction(1, 1000))
        old = post.Center((2, 4, "game", 90), 448, 0., 1., 0., None)
        owner = post.Primary(old)
        owner.select_and_present(key, int(project(ACTIVE)), 1/30, None)
        self.assertFalse(owner.receipt(key, "fenced"))
        self.assertTrue(owner.receipt(key, "lost"))
        self.assertIs(owner.accepted, old)
        retry = (2, 4, "game", 92)
        owner.select_and_present(retry, int(project(ACTIVE)), 2/30, None)
        self.assertFalse(owner.receipt(key, "shown"))
        self.assertTrue(owner.receipt(retry, "shown"))
        self.assertEqual(owner.accepted.px, int(project(ACTIVE)))

    def test_every_center_and_offset_on_each_axis(self):
        # Preserve the old half-native probe as a control. Only half
        # ACTIVE is the first bloom level at this scale.
        for axis, n in enumerate(ACTIVE):
            for count in (n, (n+1)//2, NATIVE[axis]//2, NATIVE[axis]):
                for quarter in (-129, -4, -1, 0, 1, 4, 129):
                    for i in range(count):
                        exact = Fraction((2*i+1)*n, 2*count) + Fraction(quarter-2, 4)
                        exact = max(0, min(n-1, exact))
                        expected = int(exact), min(int(exact)+1, n-1), post.f32(exact % 1)
                        for extent in (SCRATCH, NATIVE):
                            self.assertEqual(footprint(i, count, axis, extent, quarter), expected)
        self.assertRaises(ValueError, footprint, 0, 413, 1, (896, 412))
        # Rounded normalized coordinates do not prove identical index selection.
        def center(i, width):
            return post.f32(post.f32((i+.5)/width)*width)-.5
        self.assertLess(center(15, 896), 15)
        self.assertEqual(center(15, 1280), 15)
        self.assertGreater(post.f32(412.5/416)*416, 412.5)

    def test_physical_stride_and_padding(self):
        # CPU row-major texel identities. Zero outside active coverage is a
        # sentinel. Native tiled GPU addresses are deliberately unspecified.
        def image(size):
            w, h = size
            data = array("I", [0])*(w*h)
            for y in range(413):
                data[y*w:y*w+896] = array("I", range(896*y+1, 896*y+897))
            return data
        small, large = image(SCRATCH), image(NATIVE)
        for y in range(413):
            self.assertEqual(small[y*896:y*896+896], large[y*1280:y*1280+896])
        self.assertNotEqual(large[896], small[896])
        self.assertEqual(small[413*896], 0)
        for x, y in grid(ACTIVE):
            self.assertEqual(small[y*896+x], large[y*1280+x])

    def test_bloom_lease_and_terminal_support(self):
        if __package__:
            from . import m7_floor as floor
        else:
            import m7_floor as floor
        path = (72, 88, 88, 88)
        tickets = tuple(floor.example(path))
        native = ((640, 295), (320, 147), (160, 73), (80, 36))
        survey = metal.survey(metal.checked(metal.HERE/"apple_m5.csv", metal.PINS["apple_m5.csv"]))
        parent = survey["bloom_rgba16_chain"]
        self.assertEqual(parent.descriptor, ("2D", "RGBA16Float", "640", "295", "1", "1",
                                             "4", "1", SAMPLED, "Private"))
        self.assertEqual((parent.logical, parent.allocated), (2003200, 2342912))
        cases = ((0, NATIVE, native, 2003200, 54),
                 (30, (1088, 501), ((544, 251), (272, 125), (136, 62), (68, 31)), 1448672, 18),
                 (90, ACTIVE, ((448, 207), (224, 103), (112, 51), (56, 25)), 983360, 27))
        self.assertEqual(tickets[30].command.world[0][1], (1003, 2))  # fractional lens
        for index, source, levels, size, vertical in cases:
            ticket = tickets[index]
            cmd = ticket.command
            self.assertEqual(cmd.bloom, tuple(zip(native, levels)))
            self.assertEqual(8*sum(w*h for w, h in levels), size)
            for axis, n in enumerate(source):
                # Scatter every source texel into its parent. Cross-check
                # contiguous gather support, including the last corner as
                # a separable unit impulse. Box weights test normalization
                # and coverage only, independent of the optical tap kernel.
                impulse = Fraction(1)
                for physical, active in cmd.bloom:
                    count = active[axis]
                    bins = [[] for _ in range(count)]
                    for i in range(n):
                        bins[min(i//2, count-1)].append(i)
                    for j, group in enumerate(bins):
                        stop = 2*j+2 if j+1 < count else n
                        self.assertEqual(group, list(range(2*j, stop)))
                    self.assertIn(n-1, bins[-1])
                    impulse /= len(bins[-1])
                    # Grade from each active subrect. No cleared or stale
                    # neighbor may leak into the 1280x590 reconstruction.
                    for i in range(NATIVE[axis]):
                        lo, hi, weight = footprint(i, NATIVE[axis], axis, physical, source=active)
                        x = Fraction((2*i+1)*count-NATIVE[axis], 2*NATIVE[axis])
                        x = max(0, min(count-1, x))
                        self.assertEqual((lo, hi, weight),
                                         (int(x), min(int(x)+1, count-1), post.f32(x % 1)))
                    n = count
                self.assertEqual(impulse, Fraction(1, (16, vertical)[axis]))
            for invalid in (cmd.bloom[:-1], tuple(reversed(cmd.bloom)),
                            tickets[90 if index == 0 else 0].command.bloom):
                stale = ticket._replace(command=cmd._replace(bloom=invalid))
                self.assertRaises(ValueError, floor.replay, path,
                                  tickets[:index]+(stale,)+tickets[index+1:])

    def test_integer_meter_and_five_disc_taps(self):
        taps = grid(ACTIVE)
        self.assertEqual((len(set(taps)), taps[-1]), (4096, (889, 409)))
        for size, changed, outside in ((SCRATCH, 3392, 0), (NATIVE, 4096, 2071)):
            bad = grid(size)
            self.assertEqual(sum(a != b for a, b in zip(taps, bad)), changed)
            self.assertEqual(sum(x >= 896 or y >= 413 for x, y in bad), outside)
        # At 85%, 501 and 502 both produce a 251-row M0. The bloom
        # extents alone cannot detect a meter using the partial row.
        valid = grid((1088, 501))
        for height, changed in ((Fraction(1003, 2), 960), (502, 2048), (512, 4096)):
            self.assertEqual(sum(a != b for a, b in zip(valid, grid((1088, height)))), changed)
        # Synthetic asymmetric linear image, with a differently exposed
        # pre-AA input. The D17 reduction must see the completed neighborhood.
        def meter(points, gain=1):
            return post.raster([gain*(1+x+3*y)/2048 for x, y in points])
        self.assertNotEqual(meter(taps), meter(grid(SCRATCH)))
        self.assertNotEqual(meter(taps), meter(taps, 2))
        dx, dy = Fraction(1, 896), Fraction(1, 413)
        disc = [flare_uv(u, v) for u, v in ((1, 1), (1+dx, 1), (1-dx, 1),
                                            (1, 1+dy), (1, 1-dy))]
        self.assertEqual(disc, [(Fraction(1791, 2560), Fraction(825, 1180)), None,
                                (Fraction(895, 1280), Fraction(825, 1180)), None,
                                (Fraction(1791, 2560), Fraction(412, 590))])

    def test_atlas_and_glare_border_precision(self):
        # Ideal bilinear reconstruction after rounding only the normalized
        # coordinate. A precision stress, not a hardware filtering model.
        for origin, center, expected in ((0, 319.5, 319), (320, 320.5, 320)):
            tile = (origin, 0, 320, 295)
            views.check_atlas((b"m0", b"other", (1, 2, 3), tile, (center, .5, 0.)))
            error = post.f32(center/640)*640-center
            self.assertEqual(error, (1 if origin == 0 else -1)*2**-17)
            self.assertEqual(abs(error)*65504, .499755859375)
            lo, hi, weight = footprint(expected-origin, 320, 0, (640, 295),
                                       source=(320, 295))
            self.assertTrue(origin <= origin+lo <= origin+hi < origin+320)
            self.assertEqual((origin+lo, weight), (expected, 0.))
        self.assertEqual(post.f32(flare_uv(1, 1)[0])*1280-895.5, 2**-15)

    def test_premature_meter_stale_image_and_missing_effects(self):
        for eye in (False, True):
            passes, _ = chain(eye)
            check_chain(passes, eye=eye)
            grade = passes[-1]
            stale = grade._replace(sample=grade.sample[:-1]+graph.ATLAS)
            self.assertRaises(ValueError, check_chain, passes[:-1]+[stale], eye=eye)
            for i, p in enumerate(passes):
                if graph.IMAGE[0] in p.sample:
                    # A raw main color read is initialized and can pass
                    # graph validation. It still reads the wrong image.
                    raw = p._replace(sample=graph.tex("color")+p.sample[1:])
                    bad = passes[:i]+[raw]+passes[i+1:]
                    self.assertRaises(ValueError, check_chain, bad, eye=eye)
                if p.name in graph.COPIES:
                    bad = passes[:i]+[p._replace(side_effect=False)]+passes[i+1:]
                    self.assertRaises(ValueError, check_chain, bad, eye=eye)
            for i in (1, 2, 3, *range(len(passes)-6, len(passes)-1)):
                bad = list(passes)
                bad[i], bad[i+1] = bad[i+1], bad[i]
                self.assertRaises(ValueError, check_chain, bad, eye=eye)


if __name__ == "__main__":
    unittest.main()
