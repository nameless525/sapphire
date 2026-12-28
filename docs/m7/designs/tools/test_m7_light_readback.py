"""Offline fixture checks and explicit --prepare / --verify for the Metal light_probe.

Only the separate Rust executable opens a device. A missing capture never verifies.
"""
import csv
import hashlib
import itertools
import math
from pathlib import Path
import random
import struct
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest

if __package__:
    from .lighting import oracle
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from lighting import oracle

TOOLS = Path(__file__).resolve().parent
ROM_PIN = "305ce28ced50b8d814cacb40b1fe580f67a736abeb85937729934fcbcab9c8b5"
GRID_PIN = "20001004170dbef43e7436681d04dc7d16126517cc68e33ce2c606e28610b26f"
GRID = 3169
KNOTS = 1024


def require(ok, message):
    if not ok:
        raise AssertionError(message)


def f32(x):
    return struct.unpack("<f", struct.pack("<f", x))[0]


def pbr_inputs(rows):
    """Native comparison grid, all LUT knots and independent peak/rotation cases."""
    angles = [(1., 0.), (0., 1.), (-1., 0.), (.6, .8), (.8, -.6)]
    for i, row in enumerate(rows):
        yield (float(row["v"]), float(row["r"]), i % 4 != 0, (i % 7) / 6,
               angles[i % len(angles)], (.8, .6, 0.))
    for j, i in itertools.product(range(32), repeat=2):
        x, y = i / 31, j / 31
        r = .045 + .955 * (1.5 - math.sqrt(2.25 - 2 * y))
        d = x - r - .5
        v = (d + math.sqrt(d*d + 2*x*r))**2
        yield v, r, False, 0., (1., 0.), (1., 0., 0.)
    for angle, strength, enabled, h in itertools.product(
            angles, (0., .5, 1.), (False, True),
            ((1., 0., 0.), (.8, .36, .48), (.8, .48, -.36), (0., 1., 0.))):
        yield .0625, .045, enabled, strength, angle, h


def pbr_fixture(rows):
    vertices, blocks = bytearray(), bytearray()
    expected = []
    for i, (v, r, enabled, strength, (c, s), (n, t, b)) in enumerate(pbr_inputs(rows)):
        v, r, c, s, strength, n, t, b = map(f32, (v, r, c, s, strength, n, t, b))
        vertices.extend(struct.pack("<4f", n, t, b, v))
        values = [0.] * 28
        values[9] = r
        values[15:18] = strength, c, s
        header = (i % 2) | (1 << 19) | (int(enabled) << 22)
        blocks.extend(struct.pack("<28f4I", *values, header, 0, 0, 0))
        # Ordinary GGX formula in float64, independent of the shader's rescaled form.
        if enabled and strength:
            t, b = c*t + s*b, c*b - s*t
        else:
            strength = 0.
        at = max(.002, r*r*(1+strength))
        ab = max(.002, r*r*(1-strength))
        d = 1 / (math.pi * at * ab * (n*n + (t/at)**2 + (b/ab)**2)**2)
        expected.append((v, r, min(d, 60000.), (512 + i % 2) / 1024))
    return {"vs_pbr.bin": vertices, "materials.bin": blocks}, expected


def rgb9e5(rgb):
    high = max(rgb)
    exponent = max(0, math.frexp(high)[1] + 15) if high else 0
    mantissa = [round(math.ldexp(x, 24 - exponent)) for x in rgb]
    if max(mantissa) == 512:
        exponent += 1
        mantissa = [round(math.ldexp(x, 24 - exponent)) for x in rgb]
    return (exponent << 27) | sum(m << (9*c) for c, m in enumerate(mantissa))


def unpack_rgb(word):
    return tuple(math.ldexp((word >> (9*c)) & 511, (word >> 27) - 24) for c in range(3))


def cell_reference(f, n, corners):
    """Use logical corner identity and the packed numbers, never physical slot offsets."""
    length = math.hypot(*n)
    normal = [x/length for x in n] if length else (0., 1., 0.)
    weights, lights = [], []
    for i, (rgb, direction, mean, std) in enumerate(corners):
        bit = [(i >> k) & 1 for k in range(3)]
        delta = [2*(b-x) for b, x in zip(bit, f)]
        dist = math.hypot(*delta)
        dot = lambda vec: math.fsum(x*y for x, y in zip(vec, normal))
        back = max(.05, .5 + .5*dot(delta)/max(dist, 1e-4))**2
        tri = math.prod(x if b else 1-x for b, x in zip(bit, f))
        var = max(std**2, 1e-4)
        p3 = (1 + max(0., dist-mean)**2 / var)**-3
        weights.append((tri*back, p3))
        d = [x/127 for x in direction[:3]]
        t = dot(d)
        gain = 1 + 1.6*t + .4*(3*t*t - sum(x*x for x in d))
        lights.append([gain*x for x in rgb])
    fill = max(0., 1e-5 - sum(o*p for o, p in weights)/sum(o for o, _ in weights))
    final = [o*(p+fill) for o, p in weights]
    return tuple(sum(x*w for x, w in zip(channel, final))/sum(final) for channel in zip(*lights))


def cell_fixture():
    """Independent 2³ cells including X/Y/Z ring wraps, occlusion, HDR and mixed weights."""
    sentinel = struct.pack("<I", rgb9e5((8192., 0., 8192.)))
    rgb = bytearray(sentinel * (32 * 36 * 32))
    directions = bytearray(len(rgb))
    moments = bytearray(struct.pack("<ee", 4., 0.) * (5 + 12288))
    vertices, outputs = bytearray(), []
    bases = list(itertools.product([31, *range(1, 31, 2)], [11, 1, 3, 5, 7, 9], [31, *range(1, 31, 2)]))
    # Put a nonuniform field on the simultaneous X/Y/Z wrap.
    bases[0], bases[17] = bases[17], bases[0]
    bases = iter(bases)
    rng = random.Random(711)

    def add(name, probes, f=(.5,)*3, n=(0., 0., 1.)):
        base = next(bases)
        f, n = tuple(map(f32, f)), tuple(map(f32, n))
        vertices.extend(struct.pack("<6f3I", *f, *n, *base))
        corners = []
        for i, (light, direction, mean, deviation) in enumerate(probes):
            x, y, z = [(b + ((i >> k) & 1)) % width for k, (b, width) in enumerate(zip(base, (32, 12, 32)))]
            off = 4 * (x + 32*(y + 36*z))
            word = rgb9e5(light)
            struct.pack_into("<I", rgb, off, word)
            struct.pack_into("<4b", directions, off, *direction)
            encoded = struct.pack("<ee", mean, deviation)
            moments[4*(5+x+32*(y+12*z)):4*(6+x+32*(y+12*z))] = encoded
            corners.append((unpack_rgb(word), direction, *struct.unpack("<ee", encoded)))
        require(len(corners) == 8, name)
        outputs.append((name, cell_reference(f, n, corners)))

    zero = (0, 0, 0, 0)
    for name, mean in (("constant", 4.), ("occluded", 0.)):
        add(name, [((2., 4., 8.), zero, mean, 0.)] * 8)
    for name, dark in (("opposed", False), ("dark", True)):
        add(name, [(((0. if dark and i%2 else 1.),)*3, (0, 0, (-1)**i*127, i*17), 4., 0.) for i in range(8)])
    for k in range(8):
        add(f"isolated{k}", [(((1. if i == k else 0.),)*3, zero, 4. if i == k else 0., 0.) for i in range(8)])
    add("zero_norm", [((1., 2., 4.), (0, 127, 0, 127), 4., 0.)] * 8, (0.,)*3, (0.,)*3)
    add("hdr", [((8192.,)*3, (0, 0, 127, 127), 4., 0.)] * 8)
    # Float16 neighbors at the 1e-5 visible-share threshold for one visible X plane.
    threshold = math.sqrt(3.) - .25 * math.sqrt((2e-5)**(-1/3) - 1)
    word, = struct.unpack("<H", struct.pack("<e", threshold))
    for step in (-1, 0, 1):
        mean, = struct.unpack("<e", struct.pack("<H", word+step))
        add(f"fill{step}", [(((100. if i%2 else 1.),)*3, zero, 0. if i%2 else mean,
                              0. if i%2 else .25) for i in range(8)])
    for j in range(256):
        probes = []
        for _ in range(8):
            direction = [rng.uniform(-1., 1.) for _ in range(3)]
            d = [int(x*127/max(math.hypot(*direction), 1.)) for x in direction]
            probes.append(([rng.random()*16 for _ in range(3)], (*d, rng.randrange(128)),
                           rng.uniform(0., 3.), rng.uniform(.01, .5)))
        add(f"mixed{j}", probes, [rng.random() for _ in range(3)], [rng.uniform(-1., 1.) for _ in range(3)])
    return {"vs_cell.bin": vertices, "gi.rgb": rgb, "gi.dir": directions, "moments.bin": moments}, outputs


def fixtures(folder, write=False):
    core = (TOOLS / "render_core_v2.rs").read_text()
    for shader in ("r7_gi1_v3_zh2_chebyshev.wgsl", "r11_pbr_vfx_ui_v2.wgsl"):
        code = (folder / shader).read_text()
        require(f'source: r#"{code}"#,' in core, f"stale or altered {shader}")
    rom = (folder / "dfg.rg16f").read_bytes()
    table = (folder / "dfg.csv").read_bytes()
    require(hashlib.sha256(rom).hexdigest() == ROM_PIN, "wrong DFG payload")
    require(hashlib.sha256(table).hexdigest() == GRID_PIN, "wrong integration grid")
    rows = list(csv.DictReader(table.decode().splitlines()))
    require(len(rows) == GRID, "wrong grid size")
    data, pbr = pbr_fixture(rows)
    volumes, cells = cell_fixture()
    for name, payload in {**data, **volumes}.items():
        path = folder / name
        if write:
            path.write_bytes(payload)
        else:
            require(path.read_bytes() == payload, f"mismatched fixture {name}")
    return rows, list(struct.iter_unpack("<ee", rom)), pbr, cells


def prepare(folder):
    folder.mkdir(parents=True, exist_ok=True)
    require(not any(folder.iterdir()), "use an empty directory")
    with TemporaryDirectory() as build:
        exe = Path(build) / "render"
        subprocess.run(["rustc", "--edition=2021", "-O", "-C", "overflow-checks=yes",
                        "-C", "llvm-args=-fp-contract=off", "-D", "warnings",
                        TOOLS / "render_core_v2.rs", "-o", exe], check=True)
        for mode in ("--dump-wgsl", "--dump-dfg"):
            subprocess.run([exe, mode, folder], check=True)
    fixtures(folder, write=True)
    print(f"Prepared {folder}. Device readback unverified.")


def pixels(folder, name, count):
    raw = (folder / (name + ".rgba32")).read_bytes()
    require(len(raw) == 16 * count, f"wrong readback size for {name}")
    samples = list(struct.iter_unpack("<4f", raw))
    require(all(math.isfinite(x) for p in samples for x in p), f"nonfinite readback in {name}")
    return samples


def scaled(a, b):
    return abs(a-b) / max(1., abs(b))


def quality(rows, samples):
    errors, direct = [], []
    for row, (_, a, b, _) in zip(rows, samples):
        exact_a, exact_b = float(row["a"]), float(row["b"])
        require(a >= 0. and b >= 0. and a+b > .25, "invalid split sum")
        errors.extend((exact_a-a, exact_b-b))
        direct.append(abs((exact_a+exact_b)/(a+b)-1.))
    return math.sqrt(math.fsum(x*x for x in errors)/len(errors)), max(map(abs, errors)), max(direct)


def verify(folder):
    report = (folder / "device.txt").read_text()
    require("backend=Metal" in report, "no completed Metal run")
    rows, texels, pbr, cells = fixtures(folder)
    print(report)
    material = {name: pixels(folder, name, len(pbr)) for name in ("ml", "lut", "cosine", "nearest")}
    for name, samples in material.items():
        d_errors, ab_errors = [], []
        for i, ((d, a, b, hud), (v, r, ggx, alpha)) in enumerate(zip(samples, pbr)):
            require(hud == alpha, f"{name}[{i}] wrong material")
            d_errors.append(scaled(d, ggx))
            if name in ("ml", "cosine"):
                x, y = oracle.analytic(v, r)
            else:
                x, y = oracle.lookup(texels, v, r)
            ab_errors.append(max(abs(a-x), abs(b-y)))
        d_bad = sum(e > 1e-4 for e in d_errors)
        rms, peak, direct = quality(rows, samples)
        knots = max(ab_errors[GRID:GRID+KNOTS])
        print(f"{name} N={len(samples)} max_D_scaled={max(d_errors):.9g} bad_D={d_bad} "
              f"max_AB_vs_model={max(ab_errors):.9g} max_AB_knots={knots:.9g} "
              f"grid_N={GRID} AB_rms={rms:.9g} AB_peak={peak:.9g} direct_peak={direct:.9g}")
        if name == "cosine":
            require(d_bad > 1000, "strength substitution escaped detection")
        else:
            require(max(d_errors) < 1e-5, f"{name} GGX deviation")
        if name in ("ml", "cosine"):
            require(max(ab_errors) < 5e-6 and rms < .002 and direct < .009, f"{name} fit deviation")
        else:
            require(knots < 1e-5, f"{name} knot drift")
            if name == "lut":
                require(max(ab_errors) < .001 and rms < .00035 and direct < .003, "filter deviation")
            else:
                require(rms > .005, "nearest sampling escaped detection")
    for name in ("c0", "misaligned"):
        samples = pixels(folder, name, len(cells))
        errors = []
        for (tag, expected), pixel in zip(cells, samples):
            require(pixel[3] == 1., f"{name} missing {tag}")
            errors.append((max(scaled(a, b) for a, b in zip(pixel[:3], expected)), tag))
        worst, tag = max(errors)
        bad = sum(err > 1e-4 for err, _ in errors)
        print(f"{name} N={len(cells)} max_scaled={worst:.9g} worst={tag} bad={bad}")
        if name == "c0":
            require(worst < 1e-4, f"C0 mismatch in {tag}")
        else:
            require(bad > 200, "shifted moments escaped detection")
    print("Verified R7/R11 diagnostic captures and detected all three adverse controls.")


class LightFixtures(unittest.TestCase):
    def test_packed_corners_and_seams(self):
        inputs, values = cell_fixture()
        self.assertEqual(len(values), 273)
        self.assertEqual(len(inputs["moments.bin"]) - 20, 48 * 1024)
        self.assertEqual(len(inputs["gi.rgb"]), 32 * 36 * 32 * 4)
        self.assertEqual(len(inputs["gi.dir"]), len(inputs["gi.rgb"]))
        base = struct.unpack_from("<3I", inputs["vs_cell.bin"], 17*36 + 24)
        self.assertEqual(base, (31, 11, 31))
        at_seam = {bytes(inputs["gi.rgb"][i:i+4]) for i in
                   (4*(x+32*(y+36*z)) for x, y, z in itertools.product((31, 0), (11, 0), (31, 0)))}
        self.assertEqual(len(at_seam), 8)
        cells = dict(values)
        for name in ("constant", "occluded"):
            self.assertEqual(cells[name], (2., 4., 8.))
        for name, value in (("opposed", 1.8), ("dark", 1.7), ("hdr", 8192*3.4), ("zero_norm", 3.4)):
            self.assertAlmostEqual(cells[name][0], value)
        for i in range(8):
            self.assertAlmostEqual(cells[f"isolated{i}"][0], 1.)
        self.assertGreater(cells["fill-1"][0], cells["fill1"][0])

    def test_inverse_knots_and_material_slots(self):
        inputs, expected = pbr_fixture([])
        self.assertEqual(len(expected), KNOTS + 120)
        self.assertEqual(len(inputs["materials.bin"]), 128 * len(expected))
        # Ramp E in X, B in Y so the oracle lookup identifies both indices.
        ramp = [(float(i), float(j)) for j, i in itertools.product(range(32), repeat=2)]
        for k, (v, r, d, _) in enumerate(expected[:KNOTS]):
            a, b = oracle.lookup(ramp, v, r)
            self.assertAlmostEqual(a+b, k % 32, delta=2e-6)
            self.assertAlmostEqual(b, k // 32, delta=2e-6)
            self.assertLessEqual(d, 60000.)
        self.assertEqual(expected[0][2], 60000.)
        i = KNOTS + 24 + 12
        block = struct.unpack_from("<28f4I", inputs["materials.bin"], i*128)
        self.assertEqual(block[15:18], (.5, 0., 1.))
        self.assertTrue(block[28] & (1 << 22))

    def test_reject_missing_short_nonfinite_captures(self):
        with TemporaryDirectory() as tmp:
            folder = Path(tmp)
            with self.assertRaises(FileNotFoundError):
                verify(folder)
            for data in (bytes(15), struct.pack("<4f", 0., 0., math.nan, 1.)):
                (folder / "ml.rgba32").write_bytes(data)
                with self.assertRaises(AssertionError):
                    pixels(folder, "ml", 1)


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] in ("--prepare", "--verify"):
        action = prepare if sys.argv[1] == "--prepare" else verify
        action(Path(sys.argv[2]).resolve())
    else:
        print("Offline fixtures only. Device readback unverified.")
        unittest.main()
