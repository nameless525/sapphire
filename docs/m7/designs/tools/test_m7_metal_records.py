"""Offline checks of frozen wgpu diagnostics. These never open a device."""
from itertools import product, zip_longest
from math import exp, gcd
from struct import pack, unpack
import re
import unittest

if __package__:
    from . import m7_metal as metal
else:
    from pathlib import Path
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_metal as metal


TRANSFER = "transfer/apple_m5.txt"
MATERIAL = "transfer/material_m5.txt"
RECEIVER = "transfer/receiver_m5.txt"
CHAIN = "transfer/receiver_chain_m5.txt"
FOG = "transfer/fog_m5.txt"
FLOAT = "transfer/fog_float_m5.txt"
BACKEND = "metal/backend/apple_m5.txt"
STRIPS = "metal/backend/strips_m5.txt"
PINS = {
    TRANSFER: "6e3690abbbe66c2ddfdba1e33615f35ec11ca365f536084a1dfcf2d4234ec1d3",
    FLOAT: "d02151de38a0e3ffcb98a485d328efcdd92e318b1bf49605265c9a0793f21bd7",
    MATERIAL: "023b9e18f2d8b68add23ffa286a5fb7d3ff8f56044657065ced3ed36fda92ff9",
    RECEIVER: "3e6722a60978c76dedb0d4e14700d9efc81dfbf40366649ff90b3cd2de33b169",
    CHAIN: "fc0fee64932210d19c216801cb9abd3c8101f22a1b1f81b04d46d933db46548b",
    FOG: "e6752fae90b0cbfad05910bd126ee9a8bc89031785dcdc1e8331450bb55b31c6",
    BACKEND: "16d6793add3984f6d9d28902be4867789fd4caadd59b76b2de1a8a716d52b3d7",
    STRIPS: "a641663d8c5134663d97a306f11a23b73a1a62f1b87d3f721ddf8c3ad448099b",
}
ADAPTER = "adapter=Apple M5 backend=Metal wgpu=30.0.2"
SKIP = re.compile(r"SKIP (?:Metal unavailable in this build|no Metal adapter: [^\r\n]+|"
                  r"missing requested features or limits|\w+ missing usages from [^\r\n]+)\n")
OFFSET = (36 + 24 + 80 + 1 + 2 + 8) * 1024
SIGNED = OFFSET + 4096 + 2048 + 512


def align(n, unit=256):
    return (n + unit - 1) // unit * unit


def volumes():
    # Texels per row, runs per plane, physical texels per plane.
    shapes = dict(Packed=(16, 12, 64*12*4), Vertical=(6, 16, 64*8*8),
                  Transposed=(6, 32, 12*16*16), SingleX=(6, 16, 12*16*16),
                  Climb=(1, 12*16, 12*16*16), Desktop=(32, 2*36, 32*36*32),
                  Alternate=(32, 72, 32*32*36))
    cases = list(product(shapes, ("Pitched", "Tight"))) + [("Alternate", "Merged")]
    lanes = {"Alternate": 64, "Transposed": 8, "SingleX": 4, "Climb": 6}
    for name, mode in cases + [(k, "Lanes") for k in lanes]:
        width, runs, size = shapes[name]
        stride = 4*width if mode == "Tight" else 256
        rows = lanes[name] if mode == "Lanes" else (32 if mode == "Merged" else 1)
        copies = 2 * (align(runs, rows) // rows)
        staged = 2 * runs * stride
        if mode == "Lanes":
            # Interleaved planes use only the live span in the final row.
            batches = (64, 8) if name == "Alternate" else (runs,)
            staged = sum((min(rows, n)-1)*256 for n in batches) + copies*width*4
        yield f"GI1 {name} {mode} stride={stride} copies={copies} staging={staged}"
        yield f"PASS GI1 planes=2 bytes={2*size*4}"

    for count in (24, 16):
        n = count // 2
        for height, depth in ((4*count, 32), (32, 4*count)):
            # Dense copies split at every brick or lane boundary, counting shared cuts once.
            for mode, changed, copies, bricks in (
                    ("Full", count, 1, count), ("Runs", 1, 1, 8), ("Dx12Slab", 1, 1, 8),
                    ("Dense", 1, 8, 1), ("Runs", 3, 1, 8), ("Dx12Slab", 3, 1, 8),
                    ("Runs", n, n, 8*n), ("Dx12Slab", n, n, 8*n), ("Dx12Linear", n, 1, n),
                    ("Whole", n, n, align(n, 8)), ("Dense", n, n + 8 - gcd(n, 8), n)):
                unit = "dispatches" if mode == "Dx12Linear" else "copies"
                yield (f"PASS L31 256x{height}x{depth} {mode} changed={changed} {unit}={copies} "
                       f"staging={bricks*32**3} bytes={256*height*depth}")
    for count in (24, 16):
        for changed in (count, count//2):
            # The adopted 2D array needs one unpadded copy per dirty layer.
            yield (f"PASS L31 array 256x128x{count} changed={changed} copies={changed} "
                   f"staging={changed*256*128} bytes={count*256*128}")
    for w, h in ((17, 9), (640, 295)):
        chain = sum((w >> i)*(h >> i) for i in range(4))
        stacked = w * sum(h >> i for i in range(4))
        yield f"PASS D12 {w}x{h} mips=4 chain_bytes={4*chain} range_bytes={4*stacked}"
        yield "PASS D12 sampled=M0..M3 attachment=M1 rejected"
    yield "PASS all transfer and view checks"


def glyphs():
    for plane in ("Xy", "Xz"):
        yield ADAPTER
        if plane == "Xz":
            yield "adapter max_texture_dimension_3d=2048 requested=1024"
            yield "device max_texture_dimension_3d=1024"
        for case in ("Vertical", "Folded", "Coalesced", "Warm", "Fresh"):
            # Three rectangles per streamed run. Cold uploads also own book and pins.
            runs = [667*288, 667*288, 666*288]
            copies = 3 * len(runs)
            pins = pin_span = 0
            if case == "Fresh":
                runs[0] = 1024*512
                copies -= 2
            elif case != "Warm":
                runs[0] += 15*288 + 256**2
                copies += 0 if case == "Coalesced" else 2
                width = 12 if case == "Vertical" else 480
                pins = 20*288
                pin_span = pins // width * align(width)
            staged = sum(map(align, runs)) + pin_span
            yield (f"PASS {plane} {case} copies={copies} written={sum(runs)+pins} staged={staged} "
                   f"draws={len(runs)} breaks={len(runs)-1} checked={1792*528*len(runs)} mismatches=0")
    side = 20*96
    # Two taps on each exposed edge, except the globally clamped low border.
    affected = side**2 - (side - (2*20-1)*2)**2
    yield f"PASS XY/XZ linear compared={side**2} mismatches=0 unclamped_differences={affected}"


def transfer():
    yield ADAPTER
    yield from volumes()
    yield from glyphs()
    yield ADAPTER
    for case in ("Pattern", "Tagged", "Loop", "Fractional", "Poison"):
        poison = case == "Poison"
        changed = sum(8*y + p > 46*8 for y in range(48) for p in range(9)) if poison else 0
        yield re.compile(f"PASS CR3 {case} bmt_words={128*48} changed_words={3*poison} "
                         f"vat_pairs={128*48*9} bitwise_changed_pairs={changed} "
                         r"max_rgb_error=\d\.\d{9}e-[48] max_alpha_error=\d\.\d{9}e-8 max_integral_code_ulp=1")
    yield ADAPTER
    for lanes, copies in ((32, 1), (32, 31), (32, 32), (32, 33), (1, 512), (32, 512)):
        staged = align(copies, lanes) // lanes * 16*256
        yield (f"sparse lanes={lanes} copies={copies} written={copies*8*16} "
               f"staged={staged} verified={1024*512}")
    # Contiguous free cells merge into one rectangle with no padding.
    yield f"bump_shelf copies=1 glyphs=512 written={512*8*16} staged={512*8*16} verified={1024*512}"
    yield ADAPTER
    # Preserve the observed mismatch counts for both planes at each step.
    for pitch, errors in (("Some(256)", [0]*8), ("None", [0, 0, 36, 36, 72, 72, 98, 98])):
        yield f"GI1 pitch={pitch} mismatched texels [initial,X,Z,Y] × [rgb,dir]: {errors}"
    yield "REJECT omitted pitch on this adapter"
    yield ADAPTER
    for packed in (False, True):
        tile = 256**2*2
        rows = [(14 if packed else 12)*2]*5 + [11]*3
        phases = [("cold", 2, tile+128**2, tile+128*(128 if packed else 256)),
                  ("dirty", len(rows) if packed else 2, sum(rows), sum(align(r, 4 if packed else 256) for r in rows)),
                  ("warm", 0, 0, 0)]
        if not packed:
            phases.append(("square_rows", len(rows), sum(rows), sum(align(r, 4) for r in rows)))
        for phase, copies, written, staged in phases:
            yield (f"PASS packed={str(packed).lower()} phase={phase} copies={copies} written={written} "
                   f"staged={staged} lanes={4*(257**2*2+129**2)} checked={4*257*(257*2+129)} mismatches=0")


def strips():
    yield re.compile(r"Apple M5 Features .*RG11B10UFLOAT_RENDERABLE.* transient Some\(true\)")
    sides = [32 >> level for level in range(6)]
    faces = 24
    words = faces * sum(s*s for s in sides)
    pitch = faces * sum(sides) * 256
    for fmt in (None, "Rgba16Float", "Rg11b10Ufloat"):
        if fmt:
            yield f"transient {fmt} + D32 clear, resolve, discard, first pixel red"
        rows = 8 if fmt else 16
        pairs = faces * sum(align(s, rows)//rows for s in sides)
        for batch in ((False, True) if fmt else (False,)):
            if fmt:
                yield f"strip-pack {fmt} captures={faces} batch={str(batch).lower()}"
            draws = faces if batch else pairs
            if not fmt:
                draws = faces * len(sides)
            if batch:
                # One 64x24 pack target holds a face. Its 64 texels fill a 256 B row,
                # so the 16 and 7 used rows need two reads and four bank writes.
                reads, writes, read_pitch, peak = 2*faces, 4*faces, faces*(16+7)*256, 4096
            else:
                reads, writes, read_pitch, peak = pairs, pairs, pitch, rows*256
            yield (f"rf1 words={words} unused_zero={32*8*128-words} read_pitch={read_pitch} "
                   f"draws={draws} read_copies={reads} write_copies={writes} "
                   f"total_copies={reads+writes} staged_peak={peak} offset={OFFSET}")


def allocations():
    path = metal.HERE / "apple_m5.csv"
    samples = metal.survey(metal.checked(path, metal.PINS[path.name]))
    full = samples.pop("crhi_buffer").logical
    yield re.compile(r'# Metal "Apple M5" .* transient_saves_memory=Some\(true\) allocator_report=false')
    yield re.compile(r"# enabled=Features .*RG11B10UFLOAT_RENDERABLE.*")
    yield (f"# allocation observations only, host_model={metal.HOST} limit={metal.CEILING}, "
           "no residency or qualification")
    yield "buffer,vertex,request,device_delta,postdrop_delta,ten_page_screen"
    yield f"# crhi_buffer reference request={full} native_allocated={full}"
    for vertex, size in ((False, full), (True, full), (True, full-4), (True, SIGNED)):
        delta = align(size + vertex, metal.PAGE)
        decision = "reject" if delta > full else "unproven"
        yield f"buffer,{str(vertex).lower()},{size},{delta},0,{decision}"
    yield ("set,bank,capture,atlas,request,replicas,live_sets,texture_sum,buffer_delta,"
           "set_delta,cumulative_delta,resource_model_with_host")
    yield ("peak,bank,capture,atlas,request,replicas,high_water_delta,max_set_delta,"
           "postdrop_delta,max_set_with_host,increment_screen")
    common = ("cr3_shared", "gi1_native_rgb", "gi1_native_dir", "hi5_heights", "hi8_snow")
    for bank, padded in (("rf1_cube", False), ("rf1_bank32", False), ("rf1_bank32", True)):
        for fmt, atlas in product(("r11", "rgba16"), ("hi57_mip5", "hi57_trial8")):
            capture = ("rf1_strip_" if padded else "rf1_") + fmt
            width = 33 if fmt == "r11" else 32
            depth = f"rf1_strip_depth{width}" if padded else "rf1_depth"
            pack = "rf1_strip_pack" if padded else "rf1_pack"
            names = common + (bank, capture, depth, pack, atlas)
            textures = sum(samples[k].allocated for k in names)
            trials = [(SIGNED, 16), (full, 1)] if padded else [(SIGNED, 1), (full, 1), (SIGNED, 16)]
            for size, count in trials:
                key = f"{bank},{capture},{atlas},{size},{count}"
                buffer = align(size + 1, metal.PAGE)
                model = textures + buffer + metal.HOST
                # Recorded increments and spikes, independent of the resource sum.
                base = 638976 if bank == "rf1_cube" else 606208
                spikes = (8, 16) if fmt == "r11" else (7, 13)
                if padded:
                    base, spikes = 655360, ()
                steps = []
                for i in range(1, count+1):
                    steps.append(base + (size == full)*metal.PAGE + (i in spikes)*131072)
                    yield f"set,{key},{i},{textures},{buffer},{steps[-1]},{sum(steps)},{model}"
                charge = max(steps) + metal.HOST
                decision = "reject" if charge > metal.CEILING else "unproven"
                yield f"peak,{key},{sum(steps)},{max(steps)},0,{charge},{decision}"
    yield "texture,id,native_reference,allocated,difference,device_delta,view_delta,mtl_type,mtl_usage,mtl_storage"
    for name, sample in sorted(samples.items()):
        size = sample.allocated
        yield re.compile(rf"texture,{name},{size},{size},0,\d+,0,\d+,\d+,[23]")
    yield f"# compared={len(samples)} different=0 unsupported=0"


RAYS = 17 + (255 * 3 + 47) // 48


def guards(packed):
    """Count the rejected columns. Fixtures 11 and 12 overflow, 13 to 16 have a bad depth."""
    hits = [0]*RAYS
    for y, x in product(range(72), range(128)):
        hits[(y*129 + x) % RAYS] += 1
    scatter, prefix = (hits[11], hits[12]) if packed else (0, hits[11] + hits[12])
    return sum(hits[13:17]), scatter, prefix


def fog():
    # Direct rays repeat across the grid. All slices need a starting edge.
    columns = 128 * 72
    rays = RAYS
    edges = 49
    exact = exp(-48 / 2048)
    yield ADAPTER
    for name, tiles, differing, maximum, raw, explicit in (
            ("matched", 60, 132897, .000487331, 0, 0),
            ("fresh", 48, 156275, .000488611, .023170599713921547, .0231781005859375),
            ("dense", 0, 250793, .000480471, .023164942860603333, .023162841796875)):
        depth, scatter, prefix = guards(tiles != 0)
        yield (f"PASS {name} columns={columns} rejected={depth+scatter+prefix} edges={columns*edges} "
               f"seed_words={columns*tiles} max_abs_vs_mode_f64={maximum:.9f}")
        yield (f"  guards depth={depth} scatter={scatter} prefix={prefix} "
               f"traces={rays*edges}")
        yield (f"  neutral_rgb=0 all_edges={edges} "
               f"storage_vs_pack_different_channels={differing}/{columns*edges*4}")
        rgb, trans = (1518 / 65536, 2000 / 2048) if raw else (0, 1)
        yield (f"  haze_f32 rgb={raw} T={.9768323302268982 if raw else 1} "
               f"pack2x16float rgb={explicit} T={2001/2048 if raw else 1}")
        yield (f"  haze rgb={rgb} T={trans} relative_rgb={(rgb/(1-exact)-1)*100:+.5f}% "
               f"abs_T={abs(trans-exact):.7f}")
        if tiles:
            yield ("  shadow=[-0.6328125, -0.6328125, 0.6328125] foreground=0.00030517578125 "
                   f"weak=0 tiny={2**-12 if raw else 0} green_0.10=0.125 green_0.09=0")
        else:
            yield ("  shadow=[-0.6318359375, -0.6318359375, 0.6318359375] foreground=0.0003063678741455078 "
                   "weak=0.00099945068359375 tiny=0.000244140625 green_0.10=0.06317138671875 "
                   "green_0.09=0.056884765625")


def full_precision():
    yield ADAPTER
    n = 128 * 72
    yield (f"RGBA32F extent={128*7}x{72*7} integrated_bytes={n*49*16} extra_vs_half={n*49*8} "
           f"full_view_max_evals={n*48}")
    depth, scatter, prefix = guards(False)
    yield (f"PASS dense columns={n} rejected={depth+prefix} edges={n*49} seed_words=0 "
           "max_abs_vs_mode_f64=0.000002695")
    yield f"  guards depth={depth} scatter={scatter} prefix={prefix} traces={RAYS*49}"
    yield f"  neutral_rgb=0 all_edges=49 storage_vs_pack_different_channels=460845/{n*49*4}"
    yield list(fog())[-3]  # The same dense dispatch up to conversion.
    yield "  haze rgb=0.023164942860603333 T=0.9768323302268982 relative_rgb=-0.00014% abs_T=0.0000027"
    yield ("  shadow=[-0.6321205496788025, -0.6321205496788025, 0.6321205496788025] "
           "foreground=0.00030643423087894917 weak=0.0010000001639127731 tiny=0.000244140625 "
           "green_0.10=0.06321205943822861 green_0.09=0.05689085274934769")
    for key in ("weak", "haze", "green_0.10", "green_0.09"):
        yield re.compile(rf"  {re.escape(key)} stored=0\.\d+ f64=0\.\d+ relative=[+-]0\.\d{{9}}%")
    yield (f"PASS direct_precision accepted_inputs={RAYS-6} edges_per_input=49 "
           "peak_relative_rgb_pct=[0.000138957, 0.000138957, 0.000138957] "
           "limit_pct=0.005 peak_abs_T=0.0000026947 limit_T=0.00251")


def material():
    yield ADAPTER
    for base, span in [(0, 64), (256, 512)]:
        yield (f"PASS D17 pitch=256 base={base} transfer={span} occupied=64 patches=3 "
               f"post=1328 checked={1328+span} mismatches=0")


def receiver(chain=False):
    yield ADAPTER
    n = 128 * 72
    atlas, extra = n*49*16, n*48*4
    if not chain:
        yield f"RGBA32F=896x504 R32F=512x864 logical_bytes alpha={atlas} separate={atlas+extra} saved={extra}"
        yield "four_tap_logical_loads alpha=8/128B separate=12/144B"
        yield "tau=120,496 common_delta_T=[1.0, -1.5258789e-5, 0.25, 0.0]"
    for index, tau, red in [(6, 120, .6083943844), (7, 496, .9792456627)]:
        yield f"  xyzu=[{index}.0, 0.0, 0.0, {1/128}] red={red:.10f} f64={1-exp(-tau/128):.10f}"
    if chain:
        queries = 48*4*(16+4)
        bad = 48*4*(2+2)  # Two rejected columns and two affected footprints.
        negative = 48*4-1  # The zero-length segment still has zero correction.
        yield (f"PASS dense_tau -> alpha submissions=1 dispatches=2 atlas_bytes={atlas} "
               f"edges={n*49} rejected_columns={2*n//16}")
        yield (f"  queries={queries} result_bytes={queries*48} report_bytes={4*n+16*49*32} "
               f"accepted={queries-bad-negative} invalid={bad} negative={negative}")
        yield ("  peak_abs_edge_ratio_delta_resolved=[0.0000003701, 0.0000001013, 0.0000003872, 0.0000004442] "
               "peak_relative_delta_pct=0.000059807")
    else:
        queries = 48*6*(6+8)+1
        red = 1 - sum(w*exp(-tau/2) for w, tau in zip((3/8, 1/8, 3/8, 1/8), (0, .125, 1, 4)))
        yield f"  xyzu=[0.25, 0.5, 0.0, 0.5] red=0.2632074356 f64={red:.10f}"
        yield (f"PASS queries={queries} slices=48 identical_bytes={queries*48} "
               "peak_abs_ratio_delta_resolved=[0.0000001116, 0.0000000971, 0.0000001691] "
               "peak_relative_delta_pct=0.000026249")


def verify(name, data, status=0, stderr=""):
    # glyphs can finish XY before the second device request skips XZ.
    if name in (TRANSFER, FOG, FLOAT, MATERIAL, CHAIN, RECEIVER) and status == 77 and SKIP.fullmatch(stderr):
        return "skipped"
    if status or stderr or not data.endswith("\n"):
        raise ValueError("failed or incomplete probe")
    expected = {TRANSFER: transfer, FOG: fog, FLOAT: full_precision,
                MATERIAL: material, CHAIN: lambda: receiver(True), RECEIVER: receiver,
                BACKEND: allocations, STRIPS: strips}[name]()
    for i, (want, got) in enumerate(zip_longest(expected, data[:-1].split("\n")), 1):
        if not got or not (want.fullmatch(got) if isinstance(want, re.Pattern) else want == got):
            raise ValueError(f"{name} line {i} expected {want!r}, got {got!r}")
    return "complete"


class FrozenMetalRecords(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.logs = {name: metal.checked(metal.HERE.parent / name, pin) for name, pin in PINS.items()}

    def test_frozen_records(self):
        for name, data in self.logs.items():
            with self.subTest(name=name):
                self.assertEqual(verify(name, data), "complete")

    def test_fog_precision_against_analytic_lamps(self):
        # The GPU receives f32 lamp inputs. Integrate constant sources in
        # closed form, independently of the native slice-by-slice reference.
        f32 = lambda x: unpack("<f", pack("<f", x))[0]
        cases = {"weak": (f32(.001), 48.), "haze": (1., 48/2048),
                 "green_0.10": (f32(.1), 1.), "green_0.09": (f32(.09), 1.)}
        half = self.logs[FOG].split("PASS dense ")[1]
        for line in self.logs[FLOAT].splitlines()[-5:-1]:
            key, value, reference, error = line.split()
            lamp, depth = cases.pop(key)
            exact = lamp * (1 - exp(-depth))
            actual = float(value.split("=")[1])
            self.assertAlmostEqual(float(reference.split("=")[1]), exact, delta=1e-14)
            self.assertAlmostEqual(float(error.split("=")[1][:-1]), (actual/exact-1)*100., delta=6e-10)
            self.assertLess(abs(actual/exact-1), .00005)
            label = "haze rgb" if key == "haze" else key
            control = float(half.split(label+"=")[1].split()[0])
            self.assertGreater(abs(control/exact-1), .00005)
        self.assertEqual(cases, {})

    def test_incomplete_or_duplicate_without_hash_guard(self):
        for name, data in self.logs.items():
            first, rest = data.split("\n", 1)
            cropped = data.rsplit("\n", 2)[0] + "\n"
            for bad in ("", "\n", data[:-1], cropped, rest, first + "\n" + data, data + "\n"):
                with self.subTest(name=name), self.assertRaises(ValueError):
                    verify(name, bad)

    def test_counterexamples_and_totals_without_hash_guard(self):
        for name, before, after in (
                (TRANSFER, "36, 36", "0, 0"), (TRANSFER, "REJECT omitted", "PASS omitted"),
                (TRANSFER, "293436", "0"), (TRANSFER, "changed_pairs=17", "changed_pairs=0"),
                (RECEIVER, "12/144B", "8/128B"), (CHAIN, "negative=191", "negative=0"),
                (MATERIAL, "mismatches=0", "mismatches=1"),
                (FLOAT, "7225344", "3612672"), (FLOAT, "accepted_inputs=27", "accepted_inputs=33"),
                (FOG, "green_0.09=0", "green_0.09=0.057"), (FOG, "0.0002725", "0.000216"),
                (FOG, "seed_words=552960", "seed_words=442368"), (FOG, "rejected=1677", "rejected=0"),
                (BACKEND, "704512,unproven", "704512,pass"), (BACKEND, "16,16,491520", "16,15,491520"),
                (STRIPS, "draws=24 read_copies=48", "draws=240 read_copies=48"),
                (TRANSFER, "array 256x128x24 changed=12 copies=12", "array 256x128x24 changed=12 copies=16")):
            self.assertIn(before, self.logs[name])
            with self.subTest(before=before), self.assertRaises(ValueError):
                verify(name, self.logs[name].replace(before, after, 1))

    def test_unavailable_transfer_is_never_complete(self):
        reason = "SKIP Metal unavailable in this build\n"
        self.assertEqual(verify(TRANSFER, "", 77, reason), "skipped")
        xy = self.logs[TRANSFER].split("adapter max_texture_dimension_3d=")[0].split("checks\n")[1]
        self.assertEqual(verify(TRANSFER, xy, 77, "SKIP missing requested features or limits\n"), "skipped")
        for code, message in ((0, reason), (77, ""), (77, "SKIP timeout\n"), (1, reason)):
            with self.assertRaises(ValueError):
                verify(TRANSFER, self.logs[TRANSFER], code, message)


if __name__ == "__main__":
    unittest.main()
