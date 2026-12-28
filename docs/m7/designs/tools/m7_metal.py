#!/usr/bin/env python3
"""Reprice the M7 Metal descriptors offline. No renderer or device needed.

Report standalone resource sizes, independent page rounding and a separate
non-aliasing placement test. None of these measures resident memory or time.
"""
import argparse
from dataclasses import dataclass
from hashlib import sha256
import json
from pathlib import Path
import re


HERE = Path(__file__).resolve().with_name("metal")
PINS = {
    "descriptors.h": "bf15614d02557e81053738d60aebd652495dbcd58861b2d2bca287cddad31c1b",
    "layouts.m": "b7c53bdf2e9eddbee6e147eb5c3c2128cc61660097a4db82350012a5fb2ec910",
    "placement.m": "0bffce4252043a5761c33697ca1bd640db5c70fffd3a9de1d792c0350203d7dd",
    "apple_m5.csv": "ad23d14c2c00cdb5b4ad06f464bd3205d486c74c49e4808ce226e4efb589bf4a",
    "placement.csv": "87540c5f0894d6db3ab6d77153bb7700269f42142e9fdfb096d955ee7b16ed4a",
}
PAGE = 16384
HOST = 3 * PAGE
CEILING = 715264
SURVEY = ("id,type,format,width,height,depth,array_length,mips,samples,usage,storage,"
          "logical_bytes,success,allocated_bytes,heap_size,heap_align")
PLACEMENT = ("capture,name,offset_or_heap_size,align_or_heap_used,required_or_heap_current,"
             "allocated_or_buffer,end")
UNITS = {
    "None": 1, "R8Snorm": 1, "R8Unorm": 1, "R16Float": 2, "R16Uint": 2,
    "RG8Unorm": 2, "Depth16Unorm": 2, "Depth32Float": 4, "R32Uint": 4,
    "RG11B10Float": 4, "RGB10A2Unorm": 4, "RGB9E5Float": 4, "RGBA8Snorm": 4,
    "RGBA8Uint": 4, "RGBA8Unorm": 4, "RGBA8Unorm_sRGB": 4, "RGBA16Float": 8,
    "RG32Uint": 8, "Depth32Float_Stencil8": 5,  # component bits, before padding
    "ASTC_6x6_sRGB": 16, "ASTC_8x8_LDR": 16,
}
BLOCKS = {"ASTC_6x6_sRGB": 6, "ASTC_8x8_LDR": 8}
# Textures of the ML set of D39 §9.2 outside Pool 5. The 49,152 B creature bank
# is a storage buffer beside them.
HARDENED = {
    "gi1": ("gi1_v4_rgb", "gi1_v4_dir"), "rf1": ("rf1_oct",),
    "rf1_refresh": ("rf1_capture6", "rf1_oct_pack"), "hi5_heights": ("hi5_heights",),
    "hi57": ("hi57_mip5",), "hi8_snow": ("hi8_snow_strips",),
}
CREATURE_BANK = 3 * PAGE
# ML bloom return targets M1' and M2' at 1280x590. The pinned survey predates
# them, so each texture is its logical payload in whole 16 KiB pages.
BLOOM_RETURN = ((320, 147), (160, 73))
BLOOM_FORMATS = {"r11": "RG11B10Float", "rgba16": "RGBA16Float"}


@dataclass(frozen=True)
class Sample:
    descriptor: tuple
    logical: int
    allocated: int
    heap: int
    alignment: int


def checked(path, digest=None):
    if path.is_symlink() or not path.is_file():
        raise ValueError(f"expected regular file: {path}")
    with path.open("rb") as stream:
        raw = stream.read(65537)
    if len(raw) > 65536 or (digest and sha256(raw).hexdigest() != digest):
        raise ValueError(f"oversized or changed capture source: {path.name}")
    return raw.decode("utf8")


def rows(data, header):
    # Both probes emit canonical ASCII without quoting, empty cells or CR.
    lines = data.split("\n")
    if lines[0] != header or lines[-1] or len(lines) < 3:
        raise ValueError("wrong header or incomplete Metal capture")
    for line in lines[1:-1]:
        cells = tuple(line.split(","))
        if len(cells) != header.count(",") + 1 or not all(cells):
            raise ValueError("invalid capture row")
        yield cells


def number(token):
    if not re.fullmatch(r"0|[1-9][0-9]{0,9}", token):
        raise ValueError("expected a bounded unsigned decimal")
    return int(token)


def payload(kind, fmt, w, h, d, layers, mips, samples):
    if (fmt not in UNITS or min(w, h, d, layers, mips, samples) < 1
            or mips > max(w, h, d).bit_length()):
        raise ValueError("unknown format or invalid texture shape")
    block = BLOCKS.get(fmt, 1)
    units = 0
    for _ in range(mips):
        units += ((w + block - 1) // block) * ((h + block - 1) // block) * d
        w, h, d = max(1, w // 2), max(1, h // 2), max(1, d // 2)
    return units * layers * samples * (6 if kind == "CubeArray" else 1) * UNITS[fmt]


def bloom_return(mode):
    """Backed bytes of both bloom return targets. A calculation, not a capture."""
    fmt = BLOOM_FORMATS[mode]
    return sum((payload("2D", fmt, w, h, 1, 1, 1, 1) + PAGE - 1) // PAGE * PAGE
               for w, h in BLOOM_RETURN)


def survey(data, reference=None):
    out = {}
    for cells in rows(data, SURVEY):
        name, kind, fmt = cells[:3]
        dims = tuple(map(number, cells[3:9]))
        logical, success, size, heap, align = map(number, cells[11:])
        if name in out or success != 1 or payload(kind, fmt, *dims) != logical:
            raise ValueError(f"{name}: duplicate, failed descriptor or wrong byte count")
        if cells[10] == "Private":
            if not size or not heap or not align or align & (align - 1):
                raise ValueError(f"{name}: missing size or invalid alignment")
        elif cells[10] != "Memoryless" or heap or align:
            raise ValueError(f"{name}: invalid storage or memoryless heap request")
        out[name] = Sample(cells[1:11], logical, size, heap, align)
    if reference is not None and (
            out.keys() != reference.keys()
            or any(sample.descriptor != reference[k].descriptor for k, sample in out.items())):
        raise ValueError("descriptor census differs from the pinned probe")
    return out


def placed(data, samples):
    """Rebuild both offset sequences. Keep the whole live heap booked."""
    records = list(rows(data, PLACEMENT))
    results = {}
    for capture in ("rf1_r11", "rf1_rgba16"):
        names = ("hi8_snow", "rf1_cube", "rf1_pack", "hi57_square", "hi5_l4", "hi5_l3",
                 "cr3_vat", "rf1_depth", capture, "gi1_native_dir", "gi1_native_rgb",
                 "cr3_bmt_slice", "heap")
        end = 0
        for name in names:
            if not records or records[0][:2] != (capture, name):
                raise ValueError(f"{capture}: missing or disordered {name}")
            start, align, size, allocated, reported_end = map(number, records.pop(0)[2:])
            if name == "heap":
                # The final record is heap.size, usedSize, currentAllocatedSize,
                # isolated buffer.allocatedSize and the last texture end.
                if (start != 30 * PAGE or max(size, align, end) > start or end != reported_end
                        or allocated != samples["crhi_buffer"].allocated or allocated != 10 * PAGE):
                    raise ValueError("incomplete heap or buffer over budget")
                results[capture] = dict(end=end, charged=start + allocated + HOST)
                continue
            ref = samples[name]
            if ((size, align) != (ref.heap, ref.alignment) or not 0 < allocated <= size
                    or start != ((end + align - 1) // align) * align or start + size != reported_end):
                raise ValueError(f"{name}: invalid footprint, overlap or alignment")
            end = reported_end
    if records:
        raise ValueError("trailing placements")
    return results


def account(samples):
    """Sum individual reported sizes. Only the optional placement capture uses a heap."""
    def total(names):
        return sum(samples[n].allocated for n in names)

    def rounded(names):
        return sum((samples[n].allocated + PAGE - 1) // PAGE for n in names)

    def pair(keys):
        return [total(k) for k in keys]

    crhi = {}
    defaults = ("cr3_vat", "cr3_bmt", "hi5_l3", "hi5_l4", "hi57_astc")
    common = ("gi1_native_dir", "gi1_native_rgb", "hi8_snow", "crhi_buffer")
    for bank, layout in (("rf1_cube", "baseline"), ("rf1_cube", "shared"),
                         ("rf1_bank32", "bins"), ("rf1_bank32", "strips")):
        for color in (("hi57_astc",) if layout == "baseline" else ("hi57_mip5", "hi57_trial8")):
            for capture in ("rf1_r11", "rf1_rgba16"):
                maps = defaults if layout == "baseline" else ("cr3_shared", "hi5_heights", color)
                if layout == "strips":
                    depth = "rf1_strip_depth33" if capture == "rf1_r11" else "rf1_strip_depth32"
                    targets = (depth, "rf1_strip_pack", capture.replace("rf1_", "rf1_strip_"))
                else:
                    targets = ("rf1_depth", "rf1_pack", capture)
                names = common + (bank,) + targets + maps
                size = HOST + total(names)
                pages = HOST // PAGE + rounded(names)
                crhi["/".join((layout, color, capture))] = dict(
                    bytes=size, delta=size - CEILING, pages=pages, page_delta=pages * PAGE - CEILING)
    textures = {k: rounded(names) for k, names in HARDENED.items()}
    pages = sum(textures.values()) + rounded(("crhi_buffer",)) + (CREATURE_BANK + HOST) // PAGE
    hardened = dict(texture_pages=textures, pages=pages, bytes=pages * PAGE, spare=CEILING - pages * PAGE)
    shadows = {}
    for tier, new, cap in (
        ("dh", ("dh_static_compact", "dh_dynamic"), 3584),
        ("dl", ("dl_static_compact", "dl_dynamic"), 896),
        ("mh", ("mh_static", "mh_dynamic_compact"), 214),
        ("ml", ("ml_static_compact", "ml_dynamic_compact"), 128),
    ):
        old = ("ml_shadow",) * 2 if tier == "ml" else (tier + "_static", tier + "_dynamic")
        shadows[tier] = dict(reference=rounded(old), candidate=rounded(new), limit=cap)
    main = ("ml_p03", "ml_depth", "ml_near", "ml_trans", "ml_lut")
    render = {}
    for fmt in ("r11", "rgba16"):
        bloom = "bloom_" + fmt
        separate = [bloom + "_m" + str(i) for i in range(4)]
        ceil = [separate[0]] + [bloom + "_ceil" + str(i) for i in (1, 2, 3)]
        base = "ml_" + fmt
        pair_size = total([base + "_msaa", "ml_depth_msaa"])
        auxiliaries = total(main + ("ml_soft_depth", base + "_resolve", bloom + "_chain"))
        render[fmt] = dict(
            main_msaa=pair_size, msaa_margin=(35 * 1024 + 512) * 1024 - pair_size,
            memoryless=total([base + "_tile", "ml_depth_tile"]),
            bloom_chain=total([bloom + "_chain"]), bloom_split=total(separate),
            bloom_ceil=total(ceil),
            # Not part of either auxiliary subtotal below. Add it once.
            bloom_return=bloom_return(fmt),
            # These are standalone bytes. Subtracting a page-count delta
            # from a byte total misprices captures with subpage padding.
            aux_with_reference_shadows=auxiliaries + 2 * samples["ml_shadow"].allocated,
            aux_with_compact_shadows=auxiliaries + total(("ml_static_compact", "ml_dynamic_compact")))
    return dict(resources=len(samples), crhi=crhi, hardened=hardened, shadow_pages=shadows, main=render,
                gi_pair=pair([("gi1_dh_" + dim + "_rgb", "gi1_dh_" + dim + "_dir")
                              for dim in ("y", "z", "slab")]),
                l31=pair([("l31_desktop",), ("l31_desktop_z",), ("l31_mh",), ("l31_mh_z",)]),
                ui=pair([("ui_pages",), ("ui_pages_array",), ("ui_pages_xz",)]),
                map_fog=pair([("ui_map", "ui_fog"), ("ui_map_pairs", "ui_fog_strip")]))


def verify(layouts=None, placement=None):
    saved = {n: checked(HERE / n, key) for n, key in PINS.items()}
    expected = survey(saved["apple_m5.csv"])
    if len(expected) != 162:
        raise ValueError("incomplete survey")
    if placement and not layouts:
        raise ValueError("a fresh placement also requires its matching --survey")
    samples = survey(checked(layouts), expected) if layouts else expected
    result = account(samples)
    if placement or not layouts:
        result["placement"] = placed(checked(placement) if placement else saved["placement.csv"], samples)
    return result


def main():
    cli = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    cli.add_argument("--survey", type=Path, help="alternate successful layouts.m stdout")
    cli.add_argument("--placement", type=Path, help="matching successful placement.m stdout")
    opts = cli.parse_args()
    try:
        print(json.dumps(verify(opts.survey, opts.placement), indent=2, sort_keys=True))
    except (ValueError, OSError) as exc:
        cli.error(str(exc))


if __name__ == "__main__":
    main()
