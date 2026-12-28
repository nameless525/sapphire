//! P5. Vertical casts from above a nonvertical triangular road mesh.
//! For a horizontal footprint point r, contact height is road_y(r)
//! minus the bottom of the cylinder at r. Maximize it on each triangle.
//! The free support covers the face. On each edge the bottom is a max
//! of a barrel and a cap. Test the barrel stationary point, projected
//! rim intersections, footprint endpoints and both segment endpoints.
//! Static fixture only. No rounded convex margin or oblique suspension.

use super::*;

type V = [f64; 3];
const EPS: f64 = 1e-10; // local 32 m patch, unit triangle edges

fn dot(a: V, b: V) -> f64 {
    (a[0] * b[0] + a[1] * b[1]) + a[2] * b[2]
}
fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn det(a: V, b: V) -> f64 {
    a[0] * b[2] - a[2] * b[0]
}

#[derive(Clone, Copy)]
struct Cylinder {
    from: V,
    axis: V,
    radius: f64,
    half: f64,
    h: f64,
    extent: [f64; 2],
}

impl Cylinder {
    fn new(from: [f32; 3], axle: [f32; 3], radius: f32, half: f32) -> Self {
        let a = axle.map(f64::from);
        let len = dot(a, a).sqrt();
        let axis = a.map(|v| v / len);
        let h = (axis[0] * axis[0] + axis[2] * axis[2]).sqrt();
        assert!(h >= 0.8 && radius > 0. && half > 0.);
        let radius = f64::from(radius);
        let half = f64::from(half);
        let extent =
            [axis[0], axis[2]].map(|x| half * x.abs() + radius * (1. - x * x).max(0.).sqrt() + EPS);
        Self {
            from: from.map(f64::from),
            axis,
            radius,
            half,
            h,
            extent,
        }
    }

    /// Rotate x,z into horizontal coordinates along and across the axle.
    fn local(&self, p: V) -> V {
        let (x, z) = (p[0] - self.from[0], p[2] - self.from[2]);
        [
            (x * self.axis[0] + z * self.axis[2]) / self.h,
            p[1],
            (z * self.axis[0] - x * self.axis[2]) / self.h,
        ]
    }

    /// Offset y satisfies |h u + a_y y| <= w and
    /// (h y - a_y u)^2 + v^2 <= R^2.
    #[inline]
    fn point(&self, [u, y, v]: V) -> f64 {
        let r2 = self.radius * self.radius - v * v;
        if r2 < -EPS {
            return f64::NEG_INFINITY;
        }
        let s = r2.max(0.).sqrt();
        let ay = self.axis[1];
        let low = (ay * u - s) / self.h;
        let along = self.h * u + ay * low;
        if along.abs() <= self.half + EPS {
            return y - low;
        }
        if ay == 0. || along * ay >= 0. {
            return f64::NEG_INFINITY;
        }
        let cap = (-self.half.copysign(ay) - self.h * u) / ay;
        if cap <= (ay * u + s) / self.h + EPS {
            y - cap
        } else {
            f64::NEG_INFINITY
        }
    }

    fn segment(&self, a: V, b: V) -> f64 {
        let [du, dy, dv] = sub(b, a);
        let mut best = self.point(a); // the next edge owns b
        let mut visit = |t: f64| {
            if (-EPS..=1. + EPS).contains(&t) {
                let s = t.clamp(0., 1.);
                best = best.max(self.point([a[0] + s * du, a[1] + s * dy, a[2] + s * dv]));
            }
        };
        let ay = self.axis[1];
        if dv != 0. {
            // d/dt of h*height on the barrel is m - v*dv/sqrt(R²-v²).
            let m = self.h * dy - ay * du;
            let v = self.radius * m * dv.signum() / (m * m + dv * dv).sqrt();
            for y in [v, -self.radius, self.radius] {
                visit((y - a[2]) / dv);
            }
        }
        // The projected rim at axial distance t is the ellipse
        // (u-h*t)^2 + a_y² v² = a_y² R². A horizontal axle degenerates
        // to a line segment. The barrel endpoints handle a collinear edge.
        let dz = ay * dv;
        let len2 = du * du + dz * dz;
        if len2 > 0. {
            for end in [-self.half, self.half] {
                let x = a[0] - self.h * end;
                let z = ay * a[2];
                let cross = x * dz - z * du;
                let disc = ay * ay * self.radius * self.radius * len2 - cross * cross;
                if disc >= -1e-15 * len2 {
                    let c = -(x * du + z * dz);
                    let r = disc.max(0.).sqrt();
                    visit((c - r) / len2);
                    visit((c + r) / len2);
                }
            }
        }
        best
    }

    fn triangle(&self, t: &RoadTri36) -> Option<(f64, V)> {
        let [p, q, r] = [t.v0, t.v1, t.v2].map(|x| x.map(f64::from));
        let (a, b) = (sub(q, p), sub(r, p));
        let area = det(a, b);
        if area == 0. {
            return None;
        }
        let fx = (a[1] * b[2] - a[2] * b[1]) / area;
        let fz = (a[0] * b[1] - a[1] * b[0]) / area;
        let support = [fx, -1., fz];
        let axial = dot(support, self.axis);
        let radial = std::array::from_fn(|i| support[i] - self.axis[i] * axial);
        let length = dot(radial, radial).sqrt();
        if length > 0. {
            let x = self.half.copysign(axial);
            let offset =
                std::array::from_fn(|i| x * self.axis[i] + self.radius * radial[i] / length);
            let h = sub(self.from, p);
            let point = std::array::from_fn(|i| h[i] + offset[i]);
            let u = det(point, b) / area;
            let v = det(a, point) / area;
            if u >= -EPS && v >= -EPS && u + v <= 1. + EPS {
                return Some((p[1] + fx * h[0] + fz * h[2] + dot(offset, support), support));
            }
        }
        let [p, q, r] = [p, q, r].map(|v| self.local(v));
        let best = self
            .segment(p, q)
            .max(self.segment(q, r))
            .max(self.segment(r, p));
        best.is_finite().then_some((best, support))
    }

    /// The fixture cook certifies a single support and plane throughout
    /// each 4 m tile. Boundary contacts always take the full cylinder cast.
    fn fits(&self, tile: usize) -> bool {
        let x = self.from[0] - (tile % 8) as f64 * 4.;
        let z = self.from[2] - (tile / 8) as f64 * 4.;
        x.min(4. - x) > self.extent[0] && z.min(4. - z) > self.extent[1]
    }

    fn plane(&self, record: FlatRoadTile16V2) -> Hit {
        let raw = record.nx_ny_nz_q16.map(|v| f64::from(v) / 32767.);
        let len = dot(raw, raw).sqrt();
        let n = raw.map(|x| x / len);
        let a = dot(n, self.axis);
        let dist = self.half * a.abs() + self.radius * (1. - a * a).max(0.).sqrt();
        let height =
            (dist - n[0] * self.from[0] - n[2] * self.from[2] - f64::from(record.plane_d_local))
                / n[1];
        Hit {
            height: height as f32,
            normal: n.map(|x| x as f32),
            id: [record.support_lut_idx, record.material_id],
        }
    }

    fn mesh(&self, road: &RoadPatch, ids: &[[u16; 2]], count: &mut u64) -> Option<Hit> {
        let mut stack = [0i32; 32];
        let mut len = 1;
        let mut best = f64::NEG_INFINITY;
        let mut id = usize::MAX;
        let mut normal = [0.; 3];
        while len > 0 {
            len -= 1;
            *count += 1;
            let n = &road.bvh[stack[len] as usize];
            if n.min[0] > self.from[0] + self.extent[0]
                || n.max[0] < self.from[0] - self.extent[0]
                || n.min[2] > self.from[2] + self.extent[1]
                || n.max[2] < self.from[2] - self.extent[1]
            {
                continue;
            }
            if n.left >= 0 {
                stack[len] = n.left;
                stack[len + 1] = n.right;
                len += 2;
            } else {
                *count += 1;
                let index = (-n.left - 1) as usize;
                if let Some((level, slope)) = self.triangle(&road.tris[index]) {
                    if level > best
                        || (level == best
                            && (ids[index / TRIS_PER_TILE], index) < (ids[id / TRIS_PER_TILE], id))
                    {
                        best = level;
                        id = index;
                        normal = slope;
                    }
                }
            }
        }
        if id == usize::MAX {
            return None;
        }
        assert!(best <= self.from[1], "fixture starts above the entire road");
        let scale = -1. / dot(normal, normal).sqrt();
        Some(Hit {
            height: best as f32,
            normal: normal.map(|x| (x * scale) as f32),
            id: ids[id / TRIS_PER_TILE],
        })
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Hit {
    height: f32,
    normal: [f32; 3],
    id: [u16; 2],
}

const CASTS: usize = 256 + 24 * 4;
const QUADRANT: V = [32_000., 10., -32_000.];

struct Scene<'a> {
    road: &'a RoadPatch,
    ids: [[u16; 2]; 64],
    wheels: &'a [WheelQuery],
    dist: &'a [f32],
    s: &'a [f32],
    v: &'a [f32],
}

impl Scene<'_> {
    fn run<const PLANES: bool>(&self, out: &mut [Hit; CASTS], work: &mut u64) -> u64 {
        let mut digest = Digest::new();
        let mut w = 0;
        let mut cast_count = 0;
        let mut cast = |ti: usize, c: Cylinder, w: &mut u64| {
            let hit = if PLANES && self.road.tiles[ti].flags_slope == 0 && c.fits(ti) {
                *w += 1;
                c.plane(self.road.tiles[ti])
            } else {
                c.mesh(self.road, &self.ids, w).expect("wheel in fixture")
            };
            out[cast_count] = hit;
            cast_count += 1;
            hit.height
        };
        for q in self.wheels {
            let from = std::array::from_fn(|i| (q.hub_world[i] - QUADRANT[i]) as f32);
            cast(
                q.tile_idx as usize,
                Cylinder::new(from, q.axle, q.radius, q.half_width),
                &mut w,
            );
        }
        for i in 0..self.dist.len() {
            let ti = i % 64;
            let tx = (ti % 8) as f32 * 4. + 1.5;
            let tz = (ti / 8) as f32 * 4. + 1.5;
            let mut sum = 0.;
            if self.dist[i] < 15. {
                for wheel in 0..4 {
                    let from = [tx + wheel as f32 * 0.2, 1.5, tz];
                    sum += cast(ti, Cylinder::new(from, [1., 0., 0.], 0.35, 0.12), &mut w);
                }
            } else if self.dist[i] < 40. {
                let from = [tx, 1.5, tz];
                sum = if PLANES {
                    self.road.tile_ground(ti, from, &mut w).0
                } else {
                    self.road.mesh_ground(from, &mut w)
                };
            }
            digest.push_f32(((self.s[i] + self.v[i] * (1. / 60.)) * 100.).det_round() * 0.01);
            digest.push_f32((sum * 100.).det_round() * 0.01);
        }
        assert_eq!(cast_count, CASTS);
        for hit in out {
            digest.push_f32(hit.height);
            for n in hit.normal {
                digest.push_f32(n);
            }
            digest.push_u32(u32::from(hit.id[0]) | (u32::from(hit.id[1]) << 16));
        }
        *work = w;
        digest.finish()
    }
}

pub(super) fn benchmark(
    road: &RoadPatch,
    wheels: &[WheelQuery],
    dist: &[f32],
    s: &[f32],
    v: &[f32],
    neg_ok: bool,
) -> KernelResult {
    let scene = Scene {
        road,
        wheels,
        dist,
        s,
        v,
        ids: std::array::from_fn(|i| [road.tiles[i].support_lut_idx, road.tiles[i].material_id]),
    };
    let (mut a, mut b) = ([Hit::default(); CASTS], [Hit::default(); CASTS]);
    let (mut wb, mut wo) = (0, 0);
    scene.run::<false>(&mut a, &mut wb);
    let digest = scene.run::<true>(&mut b, &mut wo);
    let (mut dh, mut dn) = (0f64, 0f64);
    for (u, v) in a.iter().zip(&b) {
        assert_eq!(u.id, v.id);
        dh = dh.max(f64::from((u.height - v.height).abs()));
        dn = dn.max(f64::from(v3_len(v3_sub(u.normal, v.normal))));
    }
    let mut misses = 0;
    let mut rerouted = 0;
    let mut old_error = 0f64;
    for (i, q) in wheels.iter().enumerate() {
        let from = std::array::from_fn(|k| (q.hub_world[k] - QUADRANT[k]) as f32);
        let c = Cylinder::new(from, q.axle, q.radius, q.half_width);
        let t = q.tile_idx as usize;
        if !c.fits(t) {
            misses += 1;
        }
        if b[i].id != scene.ids[t] {
            rerouted += 1;
        }
        let old = road.mesh_ground(from, &mut 0)
            + hub_height_above_road(q.radius, q.half_width, road.normals[t], q.axle);
        old_error = old_error.max(f64::from((old - b[i].height).abs()));
    }
    assert!(dh < 1e-5 && dn < 1e-5 && rerouted > 0 && old_error > 0.01);
    let (base_us, opt_us) = bench_paired_us(
        12,
        || black_box(&scene).run::<false>(black_box(&mut a), &mut wb),
        || black_box(&scene).run::<true>(black_box(&mut b), &mut wo),
    );
    let shared = bytes_of!(wheels, dist, s, v, a, scene.ids, road.tris, road.bvh, [0i32; 32]);
    let extra = bytes_of!(road.tiles, road.normals);
    KernelResult{
        id:"P5",name:"flat_road_vehicle_clock_v2",baseline_us:base_us,optimized_us:opt_us,cpu_saved_pct:pct_saved_f64(base_us,opt_us),
        work_metric:"box + triangle + plane tests, 352 vertical cylinders and 72 traffic rays",
        baseline_work:wb,optimized_work:wo,work_saved_pct:pct_saved_u64(wb,wo),
        mem_baseline_bytes:shared,mem_optimized_bytes:shared+extra,mem_saved_pct:pct_saved_u64(shared,shared+extra),
        oracle_max_err:dh,neg_control_passed:neg_ok,
        parity_note:format!("same supports; height {dh:.2e} m, normal {dn:.2e}; {misses} wheel footprints cross a seam, {rerouted} change support, center-ray miss {old_error:.3} m"),
        digest,invariant_ok:dh<1e-5 && dn<1e-5 && neg_ok,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Independent upper bound. For any slope p, each point on the
    // triangle satisfies y <= p.r + max_i(y_i - p.r_i). Maximize
    // p.r - offset_y over the entire cylinder, then minimize this
    // convex bound over slopes. No face or rim enumeration.
    fn dual(c: &Cylinder, t: &RoadTri36) -> f64 {
        fn minimum(f: impl Fn(f64) -> f64) -> f64 {
            let (mut lo, mut hi) = (-512., 512.);
            for _ in 0..92 {
                let a = (2. * lo + hi) / 3.;
                let b = (lo + 2. * hi) / 3.;
                if f(a) < f(b) {
                    hi = b;
                } else {
                    lo = a;
                }
            }
            f((lo + hi) * 0.5)
        }
        let pts = [t.v0, t.v1, t.v2].map(|p| p.map(f64::from));
        minimum(|x| {
            minimum(|z| {
                let q = [x, -1., z];
                let along = dot(q, c.axis);
                let radial = sub(q, c.axis.map(|v| v * along));
                let h = c.half * along.abs() + c.radius * dot(radial, radial).sqrt();
                let bound = pts.map(|p| p[1] - x * (p[0] - c.from[0]) - z * (p[2] - c.from[2]));
                h + bound[0].max(bound[1]).max(bound[2])
            })
        })
    }

    #[test]
    fn p5_analytic_cylinder_matches_convex_dual_across_face_edges_and_vertices() {
        let mut rng = SplitMix64::new(MASTER_SEED ^ 0x5c71);
        let (mut hits, mut misses) = (0, 0);
        for case in 0..512 {
            let (s, c) = det_sin_cos_f32(rng.f32_range(-3.1, 3.1));
            let roll = if case % 4 == 0 {
                0.
            } else {
                rng.f32_range(-0.6, 0.6)
            };
            let at = [rng.f32_range(-0.2, 1.2), 2., rng.f32_range(-0.2, 1.2)];
            let wheel = Cylinder::new(at, [c, roll, s], 0.35, 0.12);
            let t = RoadTri36 {
                v0: [0., rng.f32_range(-0.4, 0.4), 0.],
                v1: [1., rng.f32_range(-0.4, 0.4), 0.],
                v2: [rng.f32_range(0., 1.), rng.f32_range(-0.4, 0.4), 1.],
            };
            let bound = dual(&wheel, &t);
            if let Some((level, _)) = wheel.triangle(&t) {
                assert!(
                    (level - bound).abs() < 3e-8,
                    "case {case}: {level} vs {bound}"
                );
                hits += 1;
            } else {
                assert!(bound < -1., "case {case} possible missed wheel {bound}");
                misses += 1;
            }
        }
        assert!(hits > 200 && misses > 32);
    }

    #[test]
    fn p5_closed_rim_and_raised_seam() {
        let mut wheel = Cylinder::new([0., 2., 0.], [1., 0., 0.], 0.5, 0.125);
        let face = RoadTri36 {
            v0: [-1., 0.25, 0.5],
            v1: [1., 0.25, 0.5],
            v2: [0., 0.25, 1.],
        };
        assert_eq!(wheel.triangle(&face).unwrap().0, 0.25);
        wheel.from[2] = -0.0001;
        assert!(wheel.triangle(&face).is_none());
        wheel.from[2] = 0.;
        let edge = RoadTri36 {
            v0: [0.125, 0.5, -1.],
            v1: [0.125, 0.5, 1.],
            v2: [1., 0.5, 0.],
        };
        assert_eq!(wheel.triangle(&edge).unwrap().0, 1.);
        wheel.from[0] = -0.0001;
        assert!(wheel.triangle(&edge).is_none());
        let seam = Cylinder::new([3.875, 2., 1.], [1., 0., 0.], 0.5, 0.125);
        assert!(!seam.fits(0));
        let left = RoadTri36 {
            v0: [2., 0., 0.],
            v1: [4., 0., 0.],
            v2: [4., 0., 2.],
        };
        let right = RoadTri36 {
            v0: [4., 0.25, 0.],
            v1: [4., 0.25, 2.],
            v2: [6., 0.25, 0.],
        };
        assert_eq!(seam.triangle(&left).unwrap().0, 0.5);
        assert_eq!(seam.triangle(&right).unwrap().0, 0.75);
    }
}
