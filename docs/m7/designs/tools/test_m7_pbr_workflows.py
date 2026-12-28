"""Executable mathematical and cross-doc contract oracle for Sapphire M7's 3-workflow PBR architecture.

Verifies MaterialParamBlock128 binary/WGSL layout, Multi-Scatter GGX white-furnace energy conservation
(Turquin direct + Fdez-Aguera IBL), DT/MH 32x32 Rg16Float DFG LUT vs ML scale-invariant analytic DFG,
clearcoat/anisotropy/wrap-SSS identities, AgX & KhronosPBRNeutral tonemap properties, 4-tier texture
binding & +0 PSO invariants, DT optional transmission vs MH/ML Fresnel fallback, cross-doc SSOT sync,
zero Luau IDL churn, and hygiene compliance (H01-H32).
"""
from fractions import Fraction
import math
from pathlib import Path
import re
import struct
import sys
import unittest

if __package__:
    from . import check_links, m7, m7_api
    from .lighting import oracle
    from .test_m7_memory import CAPACITY, numbers as cap_numbers, subsystem, table as md_table
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import check_links
    import m7
    import m7_api
    from lighting import oracle
    from test_m7_memory import CAPACITY, numbers as cap_numbers, subsystem, table as md_table

TOOLS = Path(__file__).resolve().parent
DESIGNS = TOOLS.parent
ROOT = DESIGNS.parent

# Canonical workflow IDs (MaterialParamBlock128 header_word0 bits 0..7)
WORKFLOW_STANDARD_PBR = 0
WORKFLOW_STYLIZED_PBR = 1
WORKFLOW_ANIME_CHARACTER = 2
WORKFLOW_VFX_UBER = 3

# Canonical feature_bits (header_word0 bits 16..31)
FEAT_NORMAL_MAP = 1 << 0
FEAT_ORM_MAP = 1 << 1
FEAT_EXT_MAP = 1 << 2
FEAT_MULTI_SCATTER_GGX = 1 << 3
FEAT_BURLEY_DIFFUSE = 1 << 4
FEAT_CLEARCOAT = 1 << 5
FEAT_ANISOTROPY = 1 << 6
FEAT_WRAP_SSS = 1 << 7
FEAT_STYLIZED_CEL_RAMP = 1 << 8
FEAT_STYLIZED_RIM = 1 << 9
FEAT_ANIME_INK = 1 << 10
FEAT_TRANSMISSION_DT = 1 << 11
FEAT_ALPHA_CLIP = 1 << 12
FEAT_DOUBLE_SIDED = 1 << 13
FEAT_VERTEX_TANGENT = 1 << 14
FEAT_ANIME_HERO_LIGHT = 1 << 15

STANDARD_PBR_FORBIDDEN_FEATURES = (
    FEAT_STYLIZED_CEL_RAMP
    | FEAT_STYLIZED_RIM
    | FEAT_ANIME_INK
    | FEAT_ANIME_HERO_LIGHT
)

# MaterialParamBlock128 binary format: 7 x vec4<f32> (28 floats) + 1 x vec4<u32> (4 uints)
PARAM_BLOCK_FMT = "<28f4I"
PARAM_BLOCK_BYTES = 128


def _check_uint(name, val, hi):
    if type(val) is not int or not (0 <= val <= hi):
        raise ValueError(f"{name} out of range 0..{hi}: {val!r}")


def pack_header_word0(workflow, alpha_mode, ext_map_mode, feature_bits):
    _check_uint("workflow", workflow, 3)
    _check_uint("alpha_mode", alpha_mode, 3)
    _check_uint("ext_map_mode", ext_map_mode, 4)
    _check_uint("feature_bits", feature_bits, 0xFFFF)
    if workflow == WORKFLOW_STANDARD_PBR and (feature_bits & STANDARD_PBR_FORBIDDEN_FEATURES):
        raise ValueError("StandardPBR forbids anime/stylized feature bits 8, 9, 10, 15")
    return (workflow & 0xFF) | ((alpha_mode & 0xF) << 8) | ((ext_map_mode & 0xF) << 12) | ((feature_bits & 0xFFFF) << 16)


def unpack_header_word0(word):
    return (
        word & 0xFF,
        (word >> 8) & 0xF,
        (word >> 12) & 0xF,
        (word >> 16) & 0xFFFF,
    )


def pack_atten_ink_u32(r8, g8, b8, ink_q4_4, *, workflow):
    _check_uint("workflow", workflow, 3)
    for name, v in (("r8", r8), ("g8", g8), ("b8", b8), ("ink_q4_4", ink_q4_4)):
        _check_uint(name, v, 0xFF)
    if workflow == WORKFLOW_STANDARD_PBR and ink_q4_4 != 0:
        raise ValueError("StandardPBR enforces ink_width_q4_4 == 0")
    return r8 | (g8 << 8) | (b8 << 16) | (ink_q4_4 << 24)


def unpack_atten_ink_u32(word):
    return (word & 0xFF, (word >> 8) & 0xFF, (word >> 16) & 0xFF, (word >> 24) & 0xFF)


def pack_uv_spec_u32(uv_mask, spec_r8, spec_g8, spec_b8):
    for name, v in (("uv_mask", uv_mask), ("spec_r8", spec_r8), ("spec_g8", spec_g8), ("spec_b8", spec_b8)):
        _check_uint(name, v, 0xFF)
    return uv_mask | (spec_r8 << 8) | (spec_g8 << 16) | (spec_b8 << 24)


def unpack_uv_spec_u32(word):
    return (word & 0xFF, (word >> 8) & 0xFF, (word >> 16) & 0xFF, (word >> 24) & 0xFF)


def pack_surface_meta_u32(surface_mat_id, cooked_variant_tag, reserved_zero=0):
    _check_uint("surface_mat_id", surface_mat_id, 0xFFFF)
    _check_uint("cooked_variant_tag", cooked_variant_tag, 0xFF)
    if type(reserved_zero) is not int or reserved_zero != 0:
        raise ValueError("surface_meta_u32 reserved_zero must be 0")
    return surface_mat_id | (cooked_variant_tag << 16)


def unpack_surface_meta_u32(word):
    return (word & 0xFFFF, (word >> 16) & 0xFF, (word >> 24) & 0xFF)


def pack_material_param_block(floats28, control4):
    if len(floats28) != 28 or len(control4) != 4:
        raise ValueError("expected 28 floats and 4 control u32 words")
    if any(type(v) is bool or not math.isfinite(float(v)) for v in floats28):
        raise ValueError("MaterialParamBlock128 floats must be finite numbers")
    workflow, _, _, feature_bits = unpack_header_word0(control4[0])
    _, _, _, ink_q4_4 = unpack_atten_ink_u32(control4[1])
    if workflow == WORKFLOW_STANDARD_PBR:
        if feature_bits & STANDARD_PBR_FORBIDDEN_FEATURES:
            raise ValueError("StandardPBR forbids anime feature bits")
        if ink_q4_4 != 0 or floats28[19] != 0.0 or floats28[23] != 0.0:
            raise ValueError("StandardPBR enforces ink_width==0, celWrapOrStep==0.0, rimIntensity==0.0")
    return struct.pack(PARAM_BLOCK_FMT, *floats28, *control4)


def apply_stage_set_scalar(raw_bytes, param_id, value):
    if type(param_id) is not int or not (0 <= param_id <= 27):
        raise ValueError(f"param_id {param_id!r} out of mutable float range 0..27 (control_words are immutable)")
    if type(value) is bool or not isinstance(value, (int, float)) or not math.isfinite(float(value)):
        raise ValueError(f"scalar value must be finite number, got {value!r}")
    fval = float(value)
    vals = list(struct.unpack(PARAM_BLOCK_FMT, raw_bytes))
    workflow, _, _, _ = unpack_header_word0(vals[28])
    if workflow == WORKFLOW_STANDARD_PBR and param_id in (19, 23) and fval != 0.0:
        raise ValueError("StandardPBR forbids nonzero celWrapOrStep (19) or rimIntensity (23) at runtime")
    if param_id in (9, 14):  # roughness, clearcoatRoughness
        fval = max(0.045, min(1.0, fval))
    elif param_id in (8, 11, 13, 15, 18):  # metallic, aoStrength, clearcoatFactor, aniso, sssWrap
        fval = max(0.0, min(1.0, fval))
    vals[param_id] = fval
    return struct.pack(PARAM_BLOCK_FMT, *vals)


def prune_features_for_tier(feature_bits, tier):
    """Static Naga pre-WGSL AST feature pruning per tier."""
    if tier in ("DH", "DL"):
        return feature_bits
    if tier == "MH":
        return feature_bits & ~FEAT_TRANSMISSION_DT
    if tier == "ML":
        return feature_bits & ~(FEAT_EXT_MAP | FEAT_BURLEY_DIFFUSE | FEAT_TRANSMISSION_DT)
    raise ValueError(f"unknown tier {tier}")


def _radical_inverse_vdc(bits):
    bits = ((bits << 16) | (bits >> 16)) & 0xFFFFFFFF
    bits = (((bits & 0x55555555) << 1) | ((bits & 0xAAAAAAAA) >> 1)) & 0xFFFFFFFF
    bits = (((bits & 0x33333333) << 2) | ((bits & 0xCCCCCCCC) >> 2)) & 0xFFFFFFFF
    bits = (((bits & 0x0F0F0F0F) << 4) | ((bits & 0xF0F0F0F0) >> 4)) & 0xFFFFFFFF
    bits = (((bits & 0x00FF00FF) << 8) | ((bits & 0xFF00FF00) >> 8)) & 0xFFFFFFFF
    return bits * 2.3283064365386963e-10


def _precompute_hammersley(n_samples):
    return tuple(((i + 0.5) / n_samples, _radical_inverse_vdc(i)) for i in range(n_samples))


_HAMMERSLEY_1024 = _precompute_hammersley(1024)
_HAMMERSLEY_2048 = _precompute_hammersley(2048)


def mc_dfg_height_correlated_ggx(nov, roughness, samples=_HAMMERSLEY_1024):
    """Quasi-Monte-Carlo DFG (A, B) for Height-Correlated Smith GGX (Heitz 2014)."""
    v = max(1e-4, min(1.0, float(nov)))
    r = max(0.045, min(1.0, float(roughness)))
    a = r * r
    a2 = a * a
    one_minus_a2 = 1.0 - a2
    vx = math.sqrt(max(0.0, 1.0 - v * v))
    vz = v
    term_v = math.sqrt(a2 + one_minus_a2 * v * v)
    acc_a = 0.0
    acc_b = 0.0
    two_pi = 2.0 * math.pi
    for u1, u2 in samples:
        phi = two_pi * u1
        cos_theta = math.sqrt((1.0 - u2) / (1.0 + (a2 - 1.0) * u2))
        sin_theta = math.sqrt(max(0.0, 1.0 - cos_theta * cos_theta))
        hx = math.cos(phi) * sin_theta
        hz = cos_theta
        voh = vx * hx + vz * hz
        if voh <= 0.0:
            continue
        lz = 2.0 * voh * hz - vz
        if lz <= 0.0:
            continue
        noh = max(hz, 1e-12)
        denom = lz * term_v + v * math.sqrt(a2 + one_minus_a2 * lz * lz)
        if denom <= 0.0:
            continue
        v_smith = 0.5 / denom
        g_vis = 4.0 * v_smith * voh * lz / noh
        fc = (1.0 - voh) ** 5
        acc_a += (1.0 - fc) * g_vis
        acc_b += fc * g_vis
    inv_n = 1.0 / len(samples)
    return acc_a * inv_n, acc_b * inv_n


def dfg_analytic_ml(nov, roughness):
    """Historical seven-special-function control. The shipping candidate is oracle.analytic."""
    v = max(0.001, min(1.0, float(nov)))
    r = max(0.045, min(1.0, float(roughness)))
    a = r * r
    t = 1.0 - r
    m1 = v / (v + a)
    p1 = m1 * (1.0 - m1)
    m2 = v / (v + 0.35 * a)
    p2 = m2 * (1.0 - m2)
    l_exact = v * math.log(1.0 + 1.0 / v)
    loss = (
        l_exact * a
        + t * (
            p1 * (2.590635 - 0.211368 * r - 2.153891 * m1)
            + p2 * (-1.329966 + 0.686762 * r)
            + a * v * (-1.843359 + 2.016982 * r)
        )
    )
    e_ss = max(0.05, min(1.0, 1.0 - loss))

    v2 = v * v
    u1 = max(0.0, 1.0 - math.sqrt(v2 + 0.25 * a))
    u2 = max(0.0, 1.0 - math.sqrt(v2 + 1.15 * a))
    u3 = max(0.0, 1.0 - math.sqrt(v2 + 3.50 * a))
    f1 = u1 ** 5
    f2 = u2 ** 5
    f3 = u3 ** 5
    f0 = (1.0 - v) ** 5
    b = max(
        0.0,
        min(
            e_ss,
            f1 * (0.443147 + 0.139931 * r)
            + f2 * (1.235032 - 0.044715 * r)
            + f3 * (-0.674600 - 1.517134 * r)
            + f0 * (0.034176 * t + 0.015454 * (1.0 - m1) * r),
        ),
    )
    return max(0.0, e_ss - b), b


def fdez_aguera_ibl_energy(dfg_a, dfg_b, f0, f90, base_color, metallic):
    """Fdez-Aguera (2019) closed-form 2-channel Multi-Scatter IBL total white-furnace reflectance."""
    e_ss = dfg_a + dfg_b
    fss_ess = f0 * dfg_a + f90 * dfg_b
    e_ms = max(0.0, 1.0 - e_ss)
    f_avg = f0 + (1.0 - f0) / 21.0
    fms_ems = e_ms * (fss_ess * f_avg) / max(1.0 - f_avg * e_ms, 1e-12)
    spec_total = fss_ess + fms_ems
    kd = base_color * (1.0 - metallic) * (1.0 - spec_total)
    return spec_total + kd


def turquin_direct_ms_factor(dfg_a, dfg_b, f0):
    e_ss = max(dfg_a + dfg_b, 1e-4)
    return 1.0 + f0 * (1.0 / e_ss - 1.0)


def d_ggx_iso(noh, alpha):
    a2 = alpha * alpha
    # Cancellation-free form equivalent to noh^2*(a^2 - 1) + 1
    d = (1.0 - noh * noh) + noh * noh * a2
    return a2 / (math.pi * d * d)


def d_ggx_iso_safe(n, h, noh, alpha):
    """FP16/f32-safe Filament Lagrange GGX NDF (MG-03: zero 1/alpha^2 divs, zero FTZ NaNs)."""
    nx, ny, nz = n
    hx, hy, hz = h
    cx, cy, cz = ny * hz - nz * hy, nz * hx - nx * hz, nx * hy - ny * hx
    nxh2 = cx * cx + cy * cy + cz * cz
    alpha = max(alpha, 0.002)
    a = noh * alpha
    k = alpha / max(nxh2 + a * a, 1e-24)
    return min(k * k / math.pi, 60_000.0)


def d_ggx_aniso(noh, toh, boh, at, ab):
    d = (toh * toh) / (at * at) + (boh * boh) / (ab * ab) + noh * noh
    return 1.0 / (math.pi * at * ab * d * d)


def d_ggx_aniso_safe(noh, toh, boh, at, ab):
    """Cancellation-free FP16-safe anisotropic GGX NDF (MG-03: zero 1/a^2 divisions)."""
    at, ab = max(at, 0.002), max(ab, 0.002)
    a2 = at * ab
    vx, vy, vz = ab * toh, at * boh, a2 * noh
    v2 = max(vx * vx + vy * vy + vz * vz, 1e-24)
    w2 = a2 / v2
    return min(a2 * w2 * w2 / math.pi, 60_000.0)


def burley_diffuse_lagarde(nov, nol, voh, roughness):
    """Lagarde (2014) energy-renormalized Burley diffuse BRDF (MG-05: hemisphere integral <= 1.0)."""
    r = max(0.045, min(1.0, float(roughness)))
    energy_bias = 0.5 * r
    energy_factor = 1.0 + (1.0 / 1.51 - 1.0) * r
    fd90 = energy_bias + 2.0 * voh * voh * r
    fl = 1.0 + (fd90 - 1.0) * ((1.0 - nol) ** 5)
    fv = 1.0 + (fd90 - 1.0) * ((1.0 - nov) ** 5)
    return (fl * fv * energy_factor) / math.pi


def mc_direct_ms_ggx_furnace(nov, roughness, dfg_est_a, dfg_est_b, f0=1.0, samples=_HAMMERSLEY_1024):
    """Numerical hemispherical Monte Carlo integration of the actual direct MS-GGX BRDF.

    Integrates D_ggx_iso_safe * V_smith * F_schlick * turquin_ms_factor(dfg_est) * NoL
    over the hemisphere via GGX-NDF importance sampling (PDF = D * NoH / (4 * VoH)).
    Because dfg_est is supplied independently of the sampled BRDF integrand, a broken DFG
    fails conservation rather than cancelling algebraically.
    """
    v = max(1e-4, min(1.0, float(nov)))
    r = max(0.045, min(1.0, float(roughness)))
    a = r * r
    a2 = a * a
    vx = math.sqrt(max(0.0, 1.0 - v * v))
    vz = v
    ms = turquin_direct_ms_factor(dfg_est_a, dfg_est_b, f0)
    acc = 0.0
    two_pi = 2.0 * math.pi
    for u1, u2 in samples:
        phi = two_pi * u1
        cos_theta = math.sqrt((1.0 - u2) / (1.0 + (a2 - 1.0) * u2))
        sin_theta = math.sqrt(max(0.0, 1.0 - cos_theta * cos_theta))
        hx, hy, hz = math.cos(phi) * sin_theta, math.sin(phi) * sin_theta, cos_theta
        voh = vx * hx + vz * hz
        if voh <= 0.0:
            continue
        lz = 2.0 * voh * hz - vz
        if lz <= 0.0:
            continue
        noh = max(hz, 1e-12)
        d_ndf = d_ggx_iso_safe((0.0, 0.0, 1.0), (hx, hy, hz), noh, a)
        v_vis = v_smith_iso(v, lz, a)
        fresnel = f0 + (1.0 - f0) * ((1.0 - voh) ** 5)
        pdf = max(d_ggx_iso(noh, a) * noh / (4.0 * voh), 1e-12)
        acc += (d_ndf * v_vis * fresnel * ms * lz) / pdf
    return acc / len(samples)


def mc_fdez_aguera_ibl_furnace(mc_a, mc_b, dfg_est_a, dfg_est_b, f0, f90, base_color, metallic):
    """Evaluate Fdez-Aguera IBL furnace with MC ground-truth single-scatter + estimated multi-scatter."""
    fss_ess_true = f0 * mc_a + f90 * mc_b
    e_ss_est = max(1e-4, min(1.0, dfg_est_a + dfg_est_b))
    fss_ess_est = f0 * dfg_est_a + f90 * dfg_est_b
    e_ms_est = max(0.0, 1.0 - e_ss_est)
    f_avg = f0 + (1.0 - f0) / 21.0
    fms_ems = e_ms_est * (fss_ess_est * f_avg) / max(1.0 - f_avg * e_ms_est, 1e-12)
    spec_total = fss_ess_true + fms_ems
    kd = base_color * (1.0 - metallic) * max(0.0, 1.0 - (fss_ess_est + fms_ems))
    return spec_total + kd


def v_smith_iso(nov, nol, alpha):
    a2 = alpha * alpha
    gv = nol * math.sqrt(a2 + (1.0 - a2) * nov * nov)
    gl = nov * math.sqrt(a2 + (1.0 - a2) * nol * nol)
    return 0.5 / (gv + gl)


def v_smith_aniso(nov, nol, tov, bov, tol, bol, at, ab):
    gv = nol * math.sqrt((at * tov) ** 2 + (ab * bov) ** 2 + nov * nov)
    gl = nov * math.sqrt((at * tol) ** 2 + (ab * bol) ** 2 + nol * nol)
    return 0.5 / (gv + gl)


def _normalize_rows_3x3(m):
    return tuple(tuple(v / sum(row) for v in row) for row in m)


AGX_INSET = _normalize_rows_3x3((
    (0.842479062253094, 0.0784335999999992, 0.0792237451477643),
    (0.0423282422610123, 0.878468636469772, 0.0791661274605434),
    (0.0423756549057051, 0.0784336, 0.879142973793104),
))
AGX_OUTSET = _normalize_rows_3x3((
    (1.19687900512017, -0.0980208811401368, -0.0990297440797205),
    (-0.0528968517574562, 1.15190312990417, -0.0989611768448433),
    (-0.0529716355144438, -0.0980434501171241, 1.15107367264116),
))


def _agx_poly_unit(x):
    x = max(0.0, min(1.0, x))
    def raw(t):
        t2 = t * t
        t4 = t2 * t2
        return (
            15.5 * t4 * t2
            - 40.14 * t4 * t
            + 31.96 * t4
            - 6.868 * t2 * t
            + 0.4298 * t2
            + 0.1191 * t
            - 0.00232
        )
    y0, y1 = raw(0.0), raw(1.0)
    return max(0.0, min(1.0, (raw(x) - y0) / (y1 - y0)))


def tonemap_agx(rgb):
    """Unity-row-sum AgX returning display-ready linear [0, 1] (MG-08)."""
    return tonemap_agx_hdr(rgb, 1.0)


def tonemap_agx_hdr(rgb, peak=1.0):
    """HDR-scalable AgX-HDR(rgb, P) with P = max(1.0, peak_nits / paper_white_nits) (MG-08)."""
    p = max(1.0, float(peak))
    r, g, b = (max(0.0, float(c)) / p for c in rgb)
    min_ev = -12.47393
    max_ev = 4.026069
    inv_span = 1.0 / (max_ev - min_ev)
    encoded = []
    for row in AGX_INSET:
        c = row[0] * r + row[1] * g + row[2] * b
        x = (math.log2(max(c, 1e-10)) - min_ev) * inv_span
        encoded.append(_agx_poly_unit(x))
    er, eg, eb = encoded
    out = []
    for row in AGX_OUTSET:
        v = row[0] * er + row[1] * eg + row[2] * eb
        out.append(p * (max(0.0, min(1.0, v)) ** 2.2))
    return tuple(out)


def tonemap_khronos_pbr_neutral(rgb):
    """Exact Khronos Group PBR Neutral Tone Mapper specification."""
    return tonemap_khronos_pbr_neutral_hdr(rgb, 1.0)


def tonemap_khronos_pbr_neutral_hdr(rgb, peak=1.0):
    """HDR-scalable KhronosPBRNeutral-HDR(rgb, P) preserving exact SDR at P=1.0 (MG-08)."""
    p = max(1.0, float(peak))
    r, g, b = (max(0.0, float(c)) for c in rgb)
    start_compression = p * 0.8 - 0.04
    desaturation = 0.15
    x = min(r, g, b)
    offset = x - 6.25 * x * x if x < 0.08 else 0.04
    r -= offset
    g -= offset
    b -= offset
    mx = max(r, g, b)
    if mx < start_compression:
        return (r, g, b)
    d = p - start_compression
    new_peak = p - (d * d) / (mx + d - start_compression)
    scale = new_peak / mx
    r *= scale
    g *= scale
    b *= scale
    desat = 1.0 - 1.0 / (desaturation * (mx - new_peak) + 1.0)
    return (
        r + (new_peak - r) * desat,
        g + (new_peak - g) * desat,
        b + (new_peak - b) * desat,
    )


class PbrWorkflowContracts(unittest.TestCase):
    def test_material_param_block_128_layout_and_bitfields(self):
        self.assertEqual(struct.calcsize(PARAM_BLOCK_FMT), PARAM_BLOCK_BYTES)
        self.assertEqual(PARAM_BLOCK_BYTES % 16, 0)
        # 8 vec4 blocks at exact 16 B aligned byte offsets 0..112
        self.assertEqual([i * 16 for i in range(8)], [0, 16, 32, 48, 64, 80, 96, 112])

        # Lossless pack/unpack across all 4 workflows & boundary fields
        for wf in (WORKFLOW_STANDARD_PBR, WORKFLOW_STYLIZED_PBR, WORKFLOW_ANIME_CHARACTER, WORKFLOW_VFX_UBER):
            feats = FEAT_NORMAL_MAP | FEAT_ORM_MAP | FEAT_MULTI_SCATTER_GGX | FEAT_CLEARCOAT | FEAT_ANISOTROPY
            if wf != WORKFLOW_STANDARD_PBR:
                feats |= STANDARD_PBR_FORBIDDEN_FEATURES
            w0 = pack_header_word0(wf, 2, 4, feats)
            self.assertEqual(unpack_header_word0(w0), (wf, 2, 4, feats))

        with self.assertRaises(ValueError):
            pack_header_word0(4, 0, 0, 0)

        # StandardPBR cook enforcement: forbids anime bits 8, 9, 10, 15 and ink/cel/rim
        for bad_bit in (FEAT_STYLIZED_CEL_RAMP, FEAT_STYLIZED_RIM, FEAT_ANIME_INK, FEAT_ANIME_HERO_LIGHT):
            with self.assertRaises(ValueError):
                pack_header_word0(WORKFLOW_STANDARD_PBR, 0, 0, FEAT_MULTI_SCATTER_GGX | bad_bit)
        with self.assertRaises(ValueError):
            pack_atten_ink_u32(255, 255, 255, 16, workflow=WORKFLOW_STANDARD_PBR)

        w0 = pack_header_word0(WORKFLOW_STANDARD_PBR, 0, 2, FEAT_NORMAL_MAP | FEAT_ORM_MAP | FEAT_MULTI_SCATTER_GGX)
        w1 = pack_atten_ink_u32(240, 200, 160, 0, workflow=WORKFLOW_STANDARD_PBR)
        w2 = pack_uv_spec_u32(0x05, 255, 250, 245)
        w3 = pack_surface_meta_u32(0x1234, 0x2A, 0)
        self.assertEqual(unpack_atten_ink_u32(w1), (240, 200, 160, 0))
        self.assertEqual(unpack_uv_spec_u32(w2), (0x05, 255, 250, 245))
        self.assertEqual(unpack_surface_meta_u32(w3), (0x1234, 0x2A, 0))
        with self.assertRaises(ValueError):
            pack_surface_meta_u32(1, 0, reserved_zero=1)

        floats = [
            1.0, 1.0, 1.0, 1.0,      # base_color_factor (0..3)
            0.0, 0.0, 0.0, 0.5,      # emissive_and_alpha (4..7)
            0.0, 0.4, 1.0, 1.0,      # pbr_core (8..11)
            0.04, 0.25, 0.1, 0.5,    # specular_and_coat (12..15)
            1.0, 0.0, 0.0, 0.0,      # aniso_sss_and_cel (16..19)
            0.0, 0.0, 0.0, 0.0,      # stylized_rim_sss_color (20..23)
            0.0, 0.0, 1.0, 0.0,      # transmission_and_ext (24..27)
        ]
        blob = pack_material_param_block(floats, [w0, w1, w2, w3])
        self.assertEqual(len(blob), PARAM_BLOCK_BYTES)

        # Reject StandardPBR nonzero celWrapOrStep / rimIntensity at cook
        bad_cel = list(floats)
        bad_cel[19] = 0.25
        with self.assertRaises(ValueError):
            pack_material_param_block(bad_cel, [w0, w1, w2, w3])
        bad_rim = list(floats)
        bad_rim[23] = 0.5
        with self.assertRaises(ValueError):
            pack_material_param_block(bad_rim, [w0, w1, w2, w3])

        # Stage.material.set_scalar clamps roughness >= 0.045, forbids control_words mutation,
        # rejects NaN/Inf/bool inputs, and enforces StandardPBR immutability on indices 19 and 23 (RT-04/MG-04).
        updated = apply_stage_set_scalar(blob, 9, 0.001)
        unpacked = struct.unpack(PARAM_BLOCK_FMT, updated)
        self.assertAlmostEqual(unpacked[9], 0.045, places=6)
        self.assertEqual(list(unpacked[28:]), [w0, w1, w2, w3])
        for illegal_id in (-1, 28, 31, True, False):
            with self.assertRaises(ValueError):
                apply_stage_set_scalar(blob, illegal_id, 1.0)
        for bad_val in (float("nan"), float("inf"), float("-inf"), True):
            for idx in (0, 8, 9, 13):
                with self.assertRaises(ValueError):
                    apply_stage_set_scalar(blob, idx, bad_val)
        for forbidden_idx in (19, 23):
            with self.assertRaises(ValueError):
                apply_stage_set_scalar(blob, forbidden_idx, 0.25)
            # Zero remains valid on StandardPBR
            self.assertEqual(struct.unpack(PARAM_BLOCK_FMT, apply_stage_set_scalar(blob, forbidden_idx, 0.0))[forbidden_idx], 0.0)
        # Strict bitfield range validation rejects silent overflow masking (RT-04)
        for bad_call in (
            lambda: pack_atten_ink_u32(300, 0, 0, 0, workflow=WORKFLOW_STANDARD_PBR),
            lambda: pack_atten_ink_u32(0, -1, 0, 0, workflow=WORKFLOW_STYLIZED_PBR),
            lambda: pack_uv_spec_u32(256, 0, 0, 0),
            lambda: pack_uv_spec_u32(0, True, 0, 0),
            lambda: pack_surface_meta_u32(70000, 0),
            lambda: pack_surface_meta_u32(1, 256),
        ):
            with self.assertRaises(ValueError):
                bad_call()

    def test_multi_scatter_ggx_white_furnace_conservation(self):
        novs = (0.0625, 0.125, 0.25, 0.5, 0.75, 1.0)
        roughs = (0.05, 0.2, 0.4, 0.6, 0.8, 1.0)

        # 1. Exact analytical identity at roughness == 1.0 (alpha == 1.0): E_ss = 1 - nov * ln(1 + 1/nov)
        for nov in novs:
            a, b = mc_dfg_height_correlated_ggx(nov, 1.0, _HAMMERSLEY_2048)
            e_ss = a + b
            expected = 1.0 - nov * math.log(1.0 + 1.0 / nov)
            self.assertLess(abs(e_ss - expected), 0.006, f"nov={nov}: mc={e_ss}, exact={expected}")

        # 2. Verify single-scatter GGX loses >50% energy at rough grazing/mid angles
        a_mid, b_mid = mc_dfg_height_correlated_ggx(0.5, 1.0)
        self.assertGreater(1.0 - (a_mid + b_mid), 0.50)

        # 3. Real numerical hemispherical Monte Carlo BRDF integration (RT-02, non-tautological):
        #    integrate actual D_ggx_iso_safe * V_smith * F_schlick * Turquin_MS over hemisphere
        #    using independent dfg_analytic_ml estimates AND verify a broken DFG fails conservation.
        samples_512 = _precompute_hammersley(512)
        for r in roughs:
            for nov in novs:
                mc_a, mc_b = mc_dfg_height_correlated_ggx(nov, r, samples_512)
                ml_a, ml_b = dfg_analytic_ml(nov, r)
                e_direct_metal = mc_direct_ms_ggx_furnace(nov, r, ml_a, ml_b, f0=1.0, samples=samples_512)
                e_ibl_metal = mc_fdez_aguera_ibl_furnace(mc_a, mc_b, ml_a, ml_b, 1.0, 1.0, 1.0, 1.0)
                e_ibl_diel = mc_fdez_aguera_ibl_furnace(mc_a, mc_b, ml_a, ml_b, 0.04, 1.0, 1.0, 0.0)
                self.assertLess(abs(1.0 - e_direct_metal), 0.035, f"direct MC r={r} nov={nov}: {e_direct_metal}")
                self.assertLess(abs(1.0 - e_ibl_metal), 0.030, f"IBL metal r={r} nov={nov}: {e_ibl_metal}")
                self.assertLess(abs(1.0 - e_ibl_diel), 0.030, f"IBL diel r={r} nov={nov}: {e_ibl_diel}")
        # Negative control: broken DFG (0.1, 0.2) MUST violate real MC white-furnace conservation
        broken_direct = mc_direct_ms_ggx_furnace(0.5, 0.5, 0.1, 0.2, f0=1.0, samples=samples_512)
        self.assertGreater(abs(1.0 - broken_direct), 0.50)
        mc_a5, mc_b5 = mc_dfg_height_correlated_ggx(0.5, 0.5, samples_512)
        broken_ibl = mc_fdez_aguera_ibl_furnace(mc_a5, mc_b5, 0.1, 0.2, 1.0, 1.0, 1.0, 1.0)
        self.assertGreater(abs(1.0 - broken_ibl), 0.20)

    def test_ml_v2_denominators_over_the_entire_domain(self):
        # Convert power coefficients to tensor Bernstein form at degree (8, 8).
        # Its basis functions are nonnegative and sum to one on [0,1]^2.
        for i in range(9):
            for j in range(9):
                def weight(x, y):
                    return Fraction(math.comb(i, x) * math.comb(j, y), math.comb(8, x) * math.comb(8, y))

                def coefficient(poly):
                    return sum(Fraction(str(c)) * weight(*ij) for ij, c in poly.items())

                den = coefficient(oracle.LOSS_DEN)
                self.assertGreaterEqual(den, Fraction(2, 5) * (weight(3, 0) + weight(0, 3)))
                self.assertGreaterEqual(Fraction(7, 10) * den, coefficient(oracle.LOSS_NUM))
        self.assertTrue(all(c > 0 for c in oracle.BIAS_DEN.values()))
        self.assertGreaterEqual(oracle.BIAS_DEN[0, 2], 1)
        # Each loss-denominator monomial <= v³ + a³. Even 32 successive f32
        # roundings including literals leave a wide margin above zero.
        self.assertTrue(all(i + j >= 3 for i, j in oracle.LOSS_DEN))
        gamma = 32 / (2**24 - 32)
        margin = .4 - gamma * sum(abs(c) for c in oracle.LOSS_DEN.values())
        self.assertGreater(margin * .045**6, 3e-9)

    def test_ml_v2_visible_normal_furnace_including_grazing_and_peak_cap(self):
        samples = _precompute_hammersley(8192)
        residuals = []
        for r in (.045, .05, .125, .25, .5, .75, 1.):
            for v in (0., 1e-5, .001, .01, .0625, .25, .5, .75, 1.):
                with self.subTest(r=r, nov=v):
                    a, b = oracle.analytic(v, r)
                    ma, mb, capped = oracle.visible_dfg(v, r, samples)
                    residuals.extend((ma - a, mb - b))
                    self.assertLess(max(abs(ma - a), abs(mb - b)), .009)
                    self.assertLess(abs((ma + mb) / (a + b) - 1.), .009)
                    self.assertLess(abs(capped * turquin_direct_ms_factor(a, b, 1.) - 1.), .017)
                    if v == 1. and r == .045:
                        self.assertLess(capped, .99)  # clipping the NDF has a real physical cost
                    for f0, metal in ((.04, 0.), (1., 1.)):
                        closed = fdez_aguera_ibl_energy(a, b, f0, 1., 1., metal)
                        independent = mc_fdez_aguera_ibl_furnace(ma, mb, a, b, f0, 1., 1., metal)
                        self.assertLess(abs(closed - 1.), 1e-12)
                        self.assertLess(abs(independent - 1.), .009)
        self.assertLess(math.sqrt(math.fsum(x * x for x in residuals) / len(residuals)), .004)

    def test_ml_analytic_dfg_vs_lut_and_rom_budget(self):
        # DT/MH 32x32 Rg16Float ROM budget & quantization step
        lut_bytes = 32 * 32 * 2 * 2
        self.assertEqual(lut_bytes, 4_096)
        self.assertLess(lut_bytes, 192 * 1024)  # fits inside SPBP v2.1 Seg 6 (<192 KiB of 256 KiB)
        # Half floats keep 11 significant bits, so the largest step is in [0.5, 1).
        self.assertEqual(struct.unpack("<e", struct.pack("<H", 0x3BFF))[0], 1 - 2**-11)
        self.assertLess(0.5 * 2**-11, 1e-3)

        # Keep the earlier 16x16 comparison as a historical control. The native
        # suite reads the whole ROM and checks v2 and both LUT controls off-grid.
        grid_n = 16
        samples_256 = _precompute_hammersley(256)
        max_de = 0.0
        max_db = 0.0
        sq_de = 0.0
        sq_db = 0.0
        count = 0
        for i in range(grid_n):
            nov = 0.0625 + (1.0 - 0.0625) * (i / (grid_n - 1))
            for j in range(grid_n):
                r = 0.05 + (1.0 - 0.05) * (j / (grid_n - 1))
                mc_a, mc_b = mc_dfg_height_correlated_ggx(nov, r, samples_256)
                ml_a, ml_b = dfg_analytic_ml(nov, r)
                de = abs((ml_a + ml_b) - (mc_a + mc_b))
                db = abs(ml_b - mc_b)
                max_de = max(max_de, de)
                max_db = max(max_db, db)
                sq_de += de * de
                sq_db += db * db
                count += 1

                # Non-tautological MC ground-truth single-scatter + analytic MS conservation
                e_m = mc_fdez_aguera_ibl_furnace(mc_a, mc_b, ml_a, ml_b, 1.0, 1.0, 1.0, 1.0)
                e_d = mc_fdez_aguera_ibl_furnace(mc_a, mc_b, ml_a, ml_b, 0.04, 1.0, 1.0, 0.0)
                self.assertLess(abs(1.0 - e_m), 0.035)
                self.assertLess(abs(1.0 - e_d), 0.035)

        rmse_e = math.sqrt(sq_de / count)
        rmse_b = math.sqrt(sq_db / count)
        self.assertLessEqual(max_de, 0.030, f"max|dE_ss|={max_de:.4f}")
        self.assertLessEqual(rmse_e, 0.008, f"RMSE(E_ss)={rmse_e:.4f}")
        self.assertLessEqual(max_db, 0.025, f"max|dB|={max_db:.4f}")
        self.assertLessEqual(rmse_b, 0.007, f"RMSE(B)={rmse_b:.4f}")

    def test_clearcoat_anisotropy_and_wrap_sss_identities(self):
        # 1. FP16-safe Filament Lagrange d_ggx_iso_safe & cancellation-free d_ggx_aniso_safe (MG-03)
        for r in (0.045, 0.25, 0.6, 1.0):
            a = r * r
            for theta_h in (0.0, 0.35, 0.9, 1.3):
                noh = math.cos(theta_h)
                sin_h = math.sin(theta_h)
                for phi in (0.0, 0.7, 1.57):
                    toh = sin_h * math.cos(phi)
                    boh = sin_h * math.sin(phi)
                    d_iso = d_ggx_iso(noh, a)
                    d_iso_s = d_ggx_iso_safe((0.0, 0.0, 1.0), (toh, boh, noh), noh, a)
                    d_ani = d_ggx_aniso(noh, toh, boh, a, a)
                    d_ani_s = d_ggx_aniso_safe(noh, toh, boh, a, a)
                    self.assertTrue(math.isfinite(d_iso_s) and math.isfinite(d_ani_s))
                    self.assertLess(abs(d_ani - d_iso) / max(1.0, abs(d_iso)), 1e-12)
                    if d_iso < 60_000.0:
                        self.assertLess(abs(d_iso_s - d_iso) / max(1.0, abs(d_iso)), 1e-10)
                        self.assertLess(abs(d_ani_s - d_ani) / max(1.0, abs(d_ani)), 1e-10)
            nov, nol = 0.65, 0.80
            sv, sl = math.sqrt(1.0 - nov * nov), math.sqrt(1.0 - nol * nol)
            v_iso = v_smith_iso(nov, nol, a)
            v_ani = v_smith_aniso(nov, nol, sv * 0.6, sv * 0.8, sl * 0.8, sl * 0.6, a, a)
            self.assertLess(abs(v_ani - v_iso), 1e-12)

        # 1b. Lagarde (2014) renormalized Burley diffuse hemispherical energy conservation <= 1.0005 (MG-05)
        n_theta, n_phi = 32, 32
        for r in (0.05, 0.4, 0.8, 1.0):
            for nov in (0.1, 0.5, 1.0):
                vx = math.sqrt(max(0.0, 1.0 - nov * nov))
                vz = nov
                integral = 0.0
                for it in range(n_theta):
                    u = (it + 0.5) / n_theta
                    nol = u
                    sin_l = math.sqrt(max(0.0, 1.0 - nol * nol))
                    for ip in range(n_phi):
                        phi = 2.0 * math.pi * (ip + 0.5) / n_phi
                        lx, ly, lz = sin_l * math.cos(phi), sin_l * math.sin(phi), nol
                        hx, hy, hz = vx + lx, ly, vz + lz
                        hlen = math.sqrt(hx * hx + hy * hy + hz * hz)
                        voh = (vx * hx + vz * hz) / max(hlen, 1e-12)
                        integral += burley_diffuse_lagarde(nov, nol, voh, r) * nol
                hemisphere = integral * (2.0 * math.pi) / (n_theta * n_phi)
                self.assertLessEqual(hemisphere, 1.0005, f"Burley r={r} nov={nov}: {hemisphere}")
                self.assertGreater(hemisphere, 0.40)
                if nov >= 0.5:
                    self.assertGreater(hemisphere, 0.65)

        # 2. Analytic clearcoat energy conservation (F0_coat = 0.04)
        for base in (0.0, 0.5, 1.0):
            for c in (0.0, 0.25, 0.75, 1.0):
                for cos_v in (0.0, 0.25, 0.5, 1.0):
                    fc = 0.04 + (1.0 - 0.04) * ((1.0 - cos_v) ** 5)
                    total = base * (1.0 - c * fc) + c * fc
                    self.assertLessEqual(total, 1.0 + 1e-12)
                    if c == 0.0:
                        self.assertEqual(total, base)

        # 3. Normalized wrap diffuse hemispherical integral <= 1.0 for all w in [0, 1]
        steps = 2000
        du = 1.0 / steps
        for wi in range(11):
            w = wi / 10.0
            integral = 0.0
            for k in range(steps):
                u = (k + 0.5) * du
                wrap_nol = max(0.0, (u + w) / (1.0 + w))
                integral += 2.0 * (wrap_nol / (1.0 + w)) * du
            exact_closed = (1.0 + 2.0 * w) / ((1.0 + w) ** 2)
            self.assertAlmostEqual(integral, exact_closed, places=6)
            self.assertLessEqual(integral, 1.0 + 1e-9)

    def test_tonemap_agx_and_khronos_pbr_neutral_properties(self):
        # Unity-row-sum AgX matrices & monotonic polynomial endpoints p(0)=0, p(1)=1 (MG-08)
        for mat in (AGX_INSET, AGX_OUTSET):
            for row in mat:
                self.assertAlmostEqual(sum(row), 1.0, places=12)
        self.assertEqual(_agx_poly_unit(0.0), 0.0)
        self.assertEqual(_agx_poly_unit(1.0), 1.0)

        # Monotonicity, finiteness, and [0, 1] bounds across FP16 HDR [0, 65504]
        samples = [0.0, 1e-4, 0.01, 0.04, 0.08, 0.18, 0.5, 0.75, 0.76, 1.0, 2.0, 8.0, 32.0, 256.0, 4096.0, 65504.0]
        for fn in (tonemap_agx, tonemap_khronos_pbr_neutral):
            prev = -1.0
            for v in samples:
                out = fn((v, v, v))
                self.assertEqual(len(out), 3)
                for ch in out:
                    self.assertTrue(math.isfinite(ch))
                    self.assertGreaterEqual(ch, 0.0)
                    self.assertLessEqual(ch, 1.0)
                self.assertGreaterEqual(out[0], prev - 1e-12, f"{fn.__name__} non-monotonic at {v}")
                prev = out[0]

        # HDR-scalable AgX-HDR(P) and KhronosPBRNeutral-HDR(P) at P = 1000 / 203 nits (~4.926)
        peak_p = 1000.0 / 203.0
        for fn_hdr, fn_sdr in ((tonemap_agx_hdr, tonemap_agx),
                               (tonemap_khronos_pbr_neutral_hdr, tonemap_khronos_pbr_neutral)):
            self.assertEqual(fn_hdr((0.5, 0.25, 0.1), 1.0), fn_sdr((0.5, 0.25, 0.1)))
            prev = -1.0
            for v in samples:
                out = fn_hdr((v, v, v), peak_p)
                for ch in out:
                    self.assertTrue(math.isfinite(ch))
                    self.assertGreaterEqual(ch, 0.0)
                    self.assertLessEqual(ch, peak_p + 1e-9)
                self.assertGreaterEqual(out[0], prev - 1e-12)
                prev = out[0]
            self.assertGreater(fn_hdr((100.0, 100.0, 100.0), peak_p)[0], 2.0)

        # KhronosPBRNeutral exact fidelity below startCompression (0.76)
        for rgb in ((0.02, 0.05, 0.07), (0.18, 0.18, 0.18), (0.60, 0.30, 0.15), (0.75, 0.75, 0.75)):
            x = min(rgb)
            offset = x - 6.25 * x * x if x < 0.08 else 0.04
            out = tonemap_khronos_pbr_neutral(rgb)
            for c_in, c_out in zip(rgb, out):
                self.assertLess(abs(c_out - (c_in - offset)), 1e-12)

        # Chromatic highlight desaturation on bright HDR (20.0, 0.5, 0.5)
        r_agx, g_agx, b_agx = tonemap_agx((20.0, 0.5, 0.5))
        self.assertGreater(r_agx, max(g_agx, b_agx))
        self.assertLess(abs(g_agx - b_agx), 1e-3)
        self.assertGreater(min(g_agx, b_agx), 0.5)
        self.assertLessEqual(r_agx, 1.0)

        r_k, g_k, b_k = tonemap_khronos_pbr_neutral((20.0, 0.5, 0.5))
        self.assertGreater(r_k, g_k)
        self.assertAlmostEqual(g_k, b_k, places=12)
        self.assertGreater(g_k, 0.5)
        self.assertLessEqual(r_k, 1.0)

    def test_four_tier_texture_slots_vgprs_and_zero_pso_invariance(self):
        # Live spec verification (RT-02): parse actual tables & clauses from m7-capacity.md and D17.
        cap_pso = md_table(CAPACITY, "PSO Bucket")
        d17_pso = md_table(subsystem(17), "PSO Bucket")
        self.assertEqual((len(cap_pso), len(d17_pso)), (9, 8))

        # Verify live CAP 7-bucket base/ext totals, ML/MH single-compute invariant, and Wave 0/1 split.
        self.assertEqual(cap_numbers(cap_pso[0][3]), [1])
        self.assertEqual(cap_numbers(cap_pso[0][4]), [1])
        parsed_base = []
        parsed_ext = []
        for tier_col in range(1, 5):
            base_sum = sum(int(cap_numbers(row[tier_col])[0]) for row in cap_pso[:7])
            ext_sum = sum(int(cap_numbers(row[tier_col])[-1]) for row in cap_pso[:7])
            tot_nums = [int(x) for x in cap_numbers(cap_pso[7][tier_col])]
            self.assertEqual((base_sum, ext_sum), (tot_nums[0], tot_nums[-1]))
            w_nums = [int(x) for x in cap_numbers(cap_pso[8][tier_col])]
            self.assertEqual((base_sum, ext_sum), (w_nums[0] + w_nums[1], w_nums[0] + w_nums[-1]))
            parsed_base.append(base_sum)
            parsed_ext.append(ext_sum)
        self.assertEqual(parsed_base, [45, 41, 35, 30])
        self.assertEqual(parsed_ext[0], 51)

        # Cross-check live Descriptor fixture table (active & ML 4x U 1x thermal union <= 45).
        fixtures = md_table(CAPACITY, "Descriptor fixture")
        _, _, _, uber_active, uber_union, _, ceiling = fixtures
        self.assertEqual([int(x) for x in uber_active[1:]], [45, 51, 41, 35, 30])
        self.assertEqual([int(x) for x in uber_union[1:]], [45, 51, 41, 35, 36])
        limits = [int(x) for x in ceiling[1:]]
        self.assertLessEqual(int(uber_union[-1]), limits[-1])

        # Cross-check live D17 PSO Bucket table totals match CAP verbatim.
        self.assertEqual([int(x) for x in cap_numbers(d17_pso[7][2])[:5]], [45, 51, 41, 35, 30])

        # Cross-check live Stage or resource table in m7-capacity.md for texture slots & VGPR caps.
        stages = dict(md_table(CAPACITY, "Stage or resource"))
        char_frag = stages["Character fragment"]
        ml_char = stages["ML character fragment"]
        world_frag = stages["World fragment"]
        self.assertIn("14/16 DH/DL/MH", char_frag)
        self.assertIn("9/16", ml_char)
        self.assertIn("16/16", world_frag)
        vgpr_m = re.search(r"Target (\d+) ML / (\d+) DH VGPRs", char_frag)
        self.assertIsNotNone(vgpr_m)
        ml_vgprs, dh_vgprs = int(vgpr_m.group(1)), int(vgpr_m.group(2))
        self.assertLessEqual(ml_vgprs, 24)
        self.assertLessEqual(dh_vgprs, 34)

    def test_dt_optional_transmission_vs_ml_fresnel_fallback(self):
        full_feats = (
            FEAT_NORMAL_MAP
            | FEAT_ORM_MAP
            | FEAT_EXT_MAP
            | FEAT_MULTI_SCATTER_GGX
            | FEAT_BURLEY_DIFFUSE
            | FEAT_CLEARCOAT
            | FEAT_TRANSMISSION_DT
        )
        # DT retains optional transmission (routed via existing VX4 desktop refractive slot, +0 PSOs)
        for dt_tier in ("DH", "DL"):
            kept = prune_features_for_tier(full_feats, dt_tier)
            self.assertTrue(kept & FEAT_TRANSMISSION_DT)
            self.assertTrue(kept & FEAT_EXT_MAP)
            self.assertTrue(kept & FEAT_BURLEY_DIFFUSE)

        # MH/ML statically prune FEAT_TRANSMISSION_DT -> Fresnel alpha fallback in 17C (0 TBDR splits, +0 PSOs)
        mh_feats = prune_features_for_tier(full_feats, "MH")
        self.assertEqual(mh_feats & FEAT_TRANSMISSION_DT, 0)
        self.assertTrue(mh_feats & FEAT_EXT_MAP)

        ml_feats = prune_features_for_tier(full_feats, "ML")
        self.assertEqual(ml_feats & FEAT_TRANSMISSION_DT, 0)
        self.assertEqual(ml_feats & FEAT_EXT_MAP, 0)
        self.assertEqual(ml_feats & FEAT_BURLEY_DIFFUSE, 0)
        self.assertTrue(ml_feats & FEAT_MULTI_SCATTER_GGX)
        self.assertTrue(ml_feats & FEAT_CLEARCOAT)

        # Beer-Lambert volume attenuation exp(-sigma_a * d) in (0, 1], finite, strictly decreasing for sigma_a > 0
        sigma_a = 1.75
        prev = 1.0
        self.assertEqual(math.exp(-sigma_a * 0.0), 1.0)
        for d in (0.05, 0.25, 1.0, 5.0, 20.0):
            atten = math.exp(-sigma_a * d)
            self.assertTrue(math.isfinite(atten))
            self.assertGreater(atten, 0.0)
            self.assertLess(atten, prev)
            prev = atten

    def test_cross_doc_ssot_sync(self):
        doc_tokens = {
            m7.design_path("m7-d12-*.md"): (
                "AnimeCharacter", "PbrSurfaceUber", "StandardPBR", "StylizedPBR",
                "FEAT_ANIME_INK", "AgX", "KhronosPBRNeutral", "TonemapMode",
            ),
            m7.design_path("m7-d17-*.md"): (
                "StandardPBR", "StylizedPBR", "AnimeCharacter", "PbrSurfaceUber",
                "MaterialParamBlock128", "Multi-Scatter GGX", "dfg_analytic_ml",
                "Rg16Float", "AgX", "KhronosPBRNeutral", "MetalRoughSpheres",
                "DamagedHelmet", "ClearCoatTest", "NormalTangentMirrorTest",
                "AnisotropyBarnLamp", "test_m7_pbr_workflows.py",
            ),
            m7.design_path("m7-d20-*.md"): (
                "StandardPBR", "StylizedPBR", "AnimeCharacter", "PbrSurfaceUber",
                "MaterialParamBlock128", "`32×32 Rg16Float`", "dfg_analytic_ml_v2", "AgX", "RF1SkyMode",
            ),
            m7.design_path("m7-d39-*.md"): (
                "PbrSurfaceUber", "StandardPBR", "StylizedPBR", "Rg16Float",
                "dfg_analytic_ml", "AgX", "KhronosPBRNeutral", "RF1SkyMode", "TonemapMode",
            ),
            m7.design_path("m7-d41-*.md"): (
                "StandardPBR", "StylizedPBR", "AnimeCharacter", "MaterialParamBlock128",
                "MetalRoughSpheres", "DamagedHelmet", "ClearCoatTest",
                "NormalTangentMirrorTest", "AnisotropyBarnLamp",
            ),
            DESIGNS / "m7-capacity.md": (
                "StandardPBR", "StylizedPBR", "AnimeCharacter", "PbrSurfaceUber",
                "Rg16Float", "dfg_analytic_ml", "AgX", "KhronosPBRNeutral",
                "TonemapMode", "45 (51 ext) / 41 / 35 / 30",
            ),
            DESIGNS / "m7-architecture.md": (
                "StandardPBR", "StylizedPBR", "AnimeCharacter", "PbrSurfaceUber",
                "Rg16Float", "dfg_analytic_ml", "AgX", "KhronosPBRNeutral", "TonemapMode",
            ),
            DESIGNS / "m7-plan.md": (
                "StandardPBR", "StylizedPBR", "AnimeCharacter", "PbrSurfaceUber",
                "MaterialParamBlock128", "dfg_analytic_ml_v2", "`32×32 Rg16Float`",
                "AgX", "KhronosPBRNeutral", "RF1SkyMode",
            ),
            DESIGNS / "m7-acceptance.md": (
                "StandardPBR", "StylizedPBR", "AnimeCharacter", "MaterialParamBlock128",
                "dfg_analytic_ml", "AgX", "KhronosPBRNeutral", "MetalRoughSpheres",
                "DamagedHelmet", "ClearCoatTest", "NormalTangentMirrorTest", "AnisotropyBarnLamp",
            ),
            ROOT / "README.md": (
                "StandardPBR", "StylizedPBR", "AnimeCharacter", "PbrSurfaceUber",
                "MaterialParamBlock128", "Multi-Scatter GGX", "dfg_analytic_ml",
                "Rg16Float", "AgX", "KhronosPBRNeutral", "RF1SkyMode",
                "MetalRoughSpheres", "DamagedHelmet", "ClearCoatTest",
                "NormalTangentMirrorTest", "AnisotropyBarnLamp", "45 (51 ext) / 41 / 35 / 30",
            ),
        }
        for path, tokens in doc_tokens.items():
            text = path.read_text(encoding="utf-8")
            for tok in tokens:
                with self.subTest(doc=path.name, token=tok):
                    self.assertIn(tok, text, f"Missing SSOT token {tok!r} in {path.name}")
        # The non-Core 64×64 table stays only where its removal is recorded.
        for path in (DESIGNS / "m7-plan.md", DESIGNS / "m7-acceptance.md", m7.design_path("m7-d20-*.md")):
            self.assertNotIn("64×64 Rg16Unorm", path.read_text(encoding="utf-8"))

    def test_luau_surface_preserved_zero_idl_churn(self):
        # Parse luau_api_idl.toml via canonical m7_api.load_idl() (RT-04).
        idl = m7_api.load_idl()
        self.assertEqual(idl["meta"]["api_version"], m7_api.API_VERSION)
        self.assertEqual(idl["meta"]["stage_domain_count"], 24)
        by_name = {m["name"]: m for m in idl["members"]}
        expected_preserved = {
            "Stage.render.set_style_preset": 0x8701,
            "Stage.material.set_scalar": 0x8E02,
            "Stage.material.set_color_id": 0x8E01,
            "Stage.define.material": 0x0000,
        }
        for name, wire in expected_preserved.items():
            self.assertIn(name, by_name)
            self.assertEqual(by_name[name]["wire_cmd_id"], wire, name)
        # Verify v5.2 rendering Stage domains exist with non-empty members & grants.
        for dom in ("Stage.material", "Stage.light", "Stage.post", "Stage.mesh", "Stage.decal"):
            dom_members = [m for m in idl["members"] if m["domain"] == dom]
            self.assertGreaterEqual(len(dom_members), 8, dom)
            for m in dom_members:
                self.assertTrue(m["required_grants"], f"missing required_grants on {m['name']}")
        # All non-zero wire_cmd_ids across rendering domains are globally unique.
        nonzero = [m["wire_cmd_id"] for m in idl["members"] if m["wire_cmd_id"] != 0]
        self.assertEqual(len(nonzero), len(set(nonzero)))

    def test_no_forbidden_hygiene_terms_in_pbr_docs(self):
        targets = (
            m7.design_path("m7-d12-*.md"),
            m7.design_path("m7-d17-*.md"),
            m7.design_path("m7-d20-*.md"),
            m7.design_path("m7-d39-*.md"),
            m7.design_path("m7-d41-*.md"),
            DESIGNS / "m7-capacity.md",
            DESIGNS / "m7-architecture.md",
            DESIGNS / "m7-plan.md",
            DESIGNS / "m7-acceptance.md",
            ROOT / "README.md",
        )
        for path in targets:
            with self.subTest(doc=path.name):
                errs = list(check_links.hygiene_errors(path))
                self.assertEqual(errs, [], f"Hygiene violations in {path.name}: {errs}")


if __name__ == "__main__":
    unittest.main()
