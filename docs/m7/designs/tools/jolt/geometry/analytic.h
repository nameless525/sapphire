// Upright capsule against four boxes. Standard library only, so analytic_check.cpp runs without Jolt.
// SPDX-FileCopyrightText: 2021 Jorrit Rouwe
// SPDX-License-Identifier: MIT
#pragma once

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <cstring>

namespace trial {

inline std::uint32_t float_bits(float v) {
    std::uint32_t b;
    std::memcpy(&b, &v, sizeof(b));
    return b;
}

inline float canonicalize_zero(float v) {
    return (float_bits(v) & 0x7FFFFFFFu) == 0u ? 0.0f : v;
}

// Four axis-aligned boxes for the upright capsule test. Lanes run one after another.
struct BoxSoA4 {
    float cx[4], cy[4], cz[4];
    float hx[4], hy[4], hz[4];
};

// Four oriented boxes for the upright capsule test, without GJK or EPA. Lanes run one after another.
// Stores with world centers (cx,cy,cz), orthonormal local axes (ax,ay,az), and half-extents (hx,hy,hz).
struct ObbSoA4 {
    float cx[4], cy[4], cz[4];
    float axx[4], axy[4], axz[4];
    float ayx[4], ayy[4], ayz[4];
    float azx[4], azy[4], azz[4];
    float hx[4], hy[4], hz[4];
};

struct AnalyticContact {
    float p1x, p1y, p1z; // witness on capsule (world)
    float p2x, p2y, p2z; // witness on OBB (world)
    float nx, ny, nz;    // unit penetration axis (capsule -> OBB, canonicalized zero)
    float depth;         // penetration depth (> -sep when overlapping)
};

// Segment-vs-box distance in the box frame for one lane, with closest points. When the segment
// meets the box, return the minimum translation over the three face axes and the three
// segment-by-edge axes. A face contact names the deepest endpoint, or the middle of the embedded
// part when the segment lies parallel to the face. A segment that only touches the box can fail the
// slab test by one rounding step. Its distance then has no usable direction, so its normal comes
// from the same six axes.
inline bool analytic_segment_vs_local_box(
    float mx, float my, float mz,
    float ux, float uy, float uz, float half_h,
    float hx, float hy, float hz, float radius, float sep,
    float &out_t, float &out_bx, float &out_by, float &out_bz,
    float &out_nx, float &out_ny, float &out_nz, float &out_depth) {
    // Candidate t values along P(t) = m + t*u, t in [-half_h, +half_h]: the endpoints and the
    // face crossings, then the clamped stationary point of each interval between them. The set
    // of outside axes is constant within an interval, so no minimum is missed.
    float cands[15];
    int nc = 0;
    cands[nc++] = -half_h;
    cands[nc++] = half_h;
    const float m[3] = {mx, my, mz};
    const float u[3] = {ux, uy, uz};
    const float h[3] = {hx, hy, hz};
    for (int k = 0; k < 3; ++k) {
        if (std::fabs(u[k]) > 1e-12f) {
            float t0 = (-h[k] - m[k]) / u[k];
            float t1 = (h[k] - m[k]) / u[k];
            if (t0 > -half_h && t0 < half_h) cands[nc++] = t0;
            if (t1 > -half_h && t1 < half_h) cands[nc++] = t1;
        }
    }
    std::sort(cands, cands + nc);
    for (int i = 0, n = nc; i + 1 < n; ++i) {
        const float mid = 0.5f * (cands[i] + cands[i + 1]);
        float num = 0.0f, den = 0.0f;
        for (int k = 0; k < 3; ++k) {
            const float p = m[k] + mid * u[k];
            if (std::fabs(p) <= h[k]) continue;
            num += u[k] * (std::copysign(h[k], p) - m[k]);
            den += u[k] * u[k];
        }
        if (den > 1e-12f) cands[nc++] = std::max(cands[i], std::min(cands[i + 1], num / den));
    }
    // Check if segment intersects box interior using slab clipping [t_lo, t_hi].
    float t_lo = -half_h, t_hi = half_h;
    bool intersects = true;
    for (int k = 0; k < 3; ++k) {
        if (std::fabs(u[k]) <= 1e-12f) {
            if (m[k] < -h[k] || m[k] > h[k]) { intersects = false; break; }
        } else {
            float inv = 1.0f / u[k];
            float a = (-h[k] - m[k]) * inv;
            float b = (h[k] - m[k]) * inv;
            if (a > b) std::swap(a, b);
            t_lo = std::max(t_lo, a);
            t_hi = std::min(t_hi, b);
            if (t_lo > t_hi) { intersects = false; break; }
        }
    }
    // Minimum translation, written only by minimum_translation().
    float best = 1e30f, ax[3] = {0, 0, 0};
    bool edge = false;
    const auto minimum_translation = [&]() {
        bool cross = false;
        auto axis = [&](float x, float y, float z) {
            const float l2 = (x * x + y * y) + z * z;
            if (l2 < 1e-10f) return;
            const float inv = 1.0f / std::sqrt(l2);
            x *= inv; y *= inv; z *= inv;
            const float c = (mx * x + my * y) + mz * z;
            const float d = ((std::fabs(x) * hx + std::fabs(y) * hy) + std::fabs(z) * hz)
                + half_h * std::fabs((ux * x + uy * y) + uz * z) - std::fabs(c);
            if (d < best) { best = d; edge = cross; const float s = c < 0.0f ? -1.0f : 1.0f; ax[0] = s * x; ax[1] = s * y; ax[2] = s * z; }
        };
        axis(1, 0, 0); axis(0, 1, 0); axis(0, 0, 1);
        cross = true;
        axis(0, -uz, uy); axis(uz, 0, -ux); axis(-uy, ux, 0);
    };
    if (intersects) {
        minimum_translation();
        const float along = (ux * ax[0] + uy * ax[1]) + uz * ax[2];
        out_t = along > 1e-6f ? -half_h : along < -1e-6f ? half_h : 0.5f * (t_lo + t_hi);
        if (edge) { // edge contact: the parameter at which the moved segment meets the box edge
            int c = -1;
            for (int k = 0; k < 3; ++k)
                if (std::fabs(ax[k]) > 1e-6f && (c < 0 || std::fabs(u[k]) > std::fabs(u[c]))) c = k;
            if (c >= 0 && std::fabs(u[c]) > 1e-6f)
                out_t = std::max(-half_h, std::min(half_h, (std::copysign(h[c], ax[c]) - m[c] - ax[c] * best) / u[c]));
        }
        out_bx = mx + out_t * ux + ax[0] * best; out_by = my + out_t * uy + ax[1] * best; out_bz = mz + out_t * uz + ax[2] * best;
        out_nx = -ax[0]; out_ny = -ax[1]; out_nz = -ax[2];
        out_depth = radius + best;
        return true;
    }
    // Segment is outside OBB: minimize squared distance over the sorted candidate t values.
    float best_d2 = 1e30f, best_t = 0.0f;
    float best_bx = 0.0f, best_by = 0.0f, best_bz = 0.0f;
    for (int i = 0; i < nc; ++i) {
        float t = cands[i];
        float sx = mx + t * ux, sy = my + t * uy, sz = mz + t * uz;
        float bx = std::max(-hx, std::min(hx, sx));
        float by = std::max(-hy, std::min(hy, sy));
        float bz = std::max(-hz, std::min(hz, sz));
        float dx = sx - bx, dy = sy - by, dz = sz - bz;
        float d2 = (dx * dx + dy * dy) + dz * dz;
        if (d2 < best_d2) {
            best_d2 = d2; best_t = t;
            best_bx = bx; best_by = by; best_bz = bz;
        }
    }
    const float r_lim = radius + sep;
    if (best_d2 > r_lim * r_lim) return false;
    const float sx = mx + best_t * ux, sy = my + best_t * uy, sz = mz + best_t * uz;
    const float dist = std::sqrt(best_d2);
    out_t = best_t;
    out_bx = best_bx; out_by = best_by; out_bz = best_bz;
    // Rounding of the sample point: a few ulps of the largest coordinate. A shorter vector is noise.
    const float reach = std::max({std::fabs(mx), std::fabs(my), std::fabs(mz), hx, hy, hz}) + half_h;
    if (dist > 1e-6f * reach) {
        const float inv = 1.0f / dist;
        out_nx = (best_bx - sx) * inv;
        out_ny = (best_by - sy) * inv;
        out_nz = (best_bz - sz) * inv;
    } else {
        minimum_translation();
        out_nx = -ax[0]; out_ny = -ax[1]; out_nz = -ax[2];
    }
    out_depth = radius - dist;
    return true;
}

inline unsigned overlap_upright_capsule_obb_soa4(
    float px, float py, float pz, float half_h, float radius, float sep,
    const ObbSoA4 &obbs, AnalyticContact out[4]) {
    unsigned mask = 0;
    for (int i = 0; i < 4; ++i) {
        const float rx = px - obbs.cx[i];
        const float ry = py - obbs.cy[i];
        const float rz = pz - obbs.cz[i];
        // Transform capsule center and upright +Y segment axis into OBB local frame.
        const float mx = (rx * obbs.axx[i] + ry * obbs.axy[i]) + rz * obbs.axz[i];
        const float my = (rx * obbs.ayx[i] + ry * obbs.ayy[i]) + rz * obbs.ayz[i];
        const float mz = (rx * obbs.azx[i] + ry * obbs.azy[i]) + rz * obbs.azz[i];
        const float ux = obbs.axy[i];
        const float uy = obbs.ayy[i];
        const float uz = obbs.azy[i];
        float t = 0.f, bx = 0.f, by = 0.f, bz = 0.f, nx = 0.f, ny = 0.f, nz = 0.f, depth = 0.f;
        if (!analytic_segment_vs_local_box(mx, my, mz, ux, uy, uz, half_h,
                obbs.hx[i], obbs.hy[i], obbs.hz[i], radius, sep, t, bx, by, bz, nx, ny, nz, depth))
            continue;
        // Map local normal and OBB witness point back to world frame; canonicalize -0.0f.
        const float wnx = canonicalize_zero((nx * obbs.axx[i] + ny * obbs.ayx[i]) + nz * obbs.azx[i]);
        const float wny = canonicalize_zero((nx * obbs.axy[i] + ny * obbs.ayy[i]) + nz * obbs.azy[i]);
        const float wnz = canonicalize_zero((nx * obbs.axz[i] + ny * obbs.ayz[i]) + nz * obbs.azz[i]);
        out[i].p1x = px + wnx * radius;
        out[i].p1y = py + t + wny * radius;
        out[i].p1z = pz + wnz * radius;
        out[i].p2x = obbs.cx[i] + ((bx * obbs.axx[i] + by * obbs.ayx[i]) + bz * obbs.azx[i]);
        out[i].p2y = obbs.cy[i] + ((bx * obbs.axy[i] + by * obbs.ayy[i]) + bz * obbs.azy[i]);
        out[i].p2z = obbs.cz[i] + ((bx * obbs.axz[i] + by * obbs.ayz[i]) + bz * obbs.azz[i]);
        out[i].nx = wnx; out[i].ny = wny; out[i].nz = wnz;
        out[i].depth = depth;
        mask |= (1u << i);
    }
    return mask;
}

inline unsigned overlap_upright_capsule_aabb_soa4(
    float px, float py, float pz, float half_h, float radius_plus_sep,
    const BoxSoA4 &boxes, float out_dist_sq[4]) {
    const float r2 = radius_plus_sep * radius_plus_sep;
    unsigned mask = 0;
    for (int i = 0; i < 4; ++i) {
        const float dx = px - boxes.cx[i];
        const float dz = pz - boxes.cz[i];
        const float ex = std::max(0.0f, std::fabs(dx) - boxes.hx[i]);
        const float ez = std::max(0.0f, std::fabs(dz) - boxes.hz[i]);
        // Vertical segment [py - half_h, py + half_h] vs box Y interval [cy - hy, cy + hy].
        const float seg_lo = py - half_h;
        const float seg_hi = py + half_h;
        const float box_lo = boxes.cy[i] - boxes.hy[i];
        const float box_hi = boxes.cy[i] + boxes.hy[i];
        const float ey = std::max(0.0f, std::max(box_lo - seg_hi, seg_lo - box_hi));
        const float d2 = (ex * ex + ey * ey) + ez * ez;
        out_dist_sq[i] = d2;
        if (d2 <= r2) mask |= (1u << i);
    }
    return mask;
}
}
