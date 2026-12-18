//! The shared walkable and drawn geometry of frozen rivers. The simulation and cooker supply
//! the same minimum triangle area so both discard the same slivers without a physics dependency.

use glam::Vec3;

use super::RiverPoint;

/// The triangles of the simple polygon `outline`, `(x, z)` points in either winding, as indices into it, by
/// clipping ears: each faces up (counter-clockwise seen from above, +Y), none lies outside the outline, and
/// together they cover it. A corner on a straight line between its neighbours goes with no triangle, as does a
/// sliver thinner than the physics world takes (`min_area`, twice its area), so every triangle
/// builds. Plain `f32` arithmetic over the points in their order, so every machine clips the same ears. Should
/// rounding leave no ear a full turn round, the next convex corner goes regardless, and after a second turn any
/// corner, so it always ends.
#[must_use]
pub fn outline_triangles(outline: &[[f32; 2]], min_area: f32) -> Vec<[u32; 3]> {
    let point = |index: u32| outline[index as usize];
    // Twice the area of the triangle `a`, `b`, `c` across the ground, positive where it faces up: its normal's Y.
    let turn = |a: u32, b: u32, c: u32| {
        let ([ax, az], [bx, bz], [cx, cz]) = (point(a), point(b), point(c));
        (bz - az) * (cx - ax) - (bx - ax) * (cz - az)
    };
    let mut ring: Vec<u32> = (0..outline.len() as u32).collect();
    // Wound the way an upward triangle turns, so every ear is a positive turn.
    let twice_area: f32 = (1..ring.len().saturating_sub(1)).map(|i| turn(0, ring[i], ring[i + 1])).sum();
    if twice_area < 0.0 {
        ring.reverse();
    }
    let mut triangles = Vec::with_capacity(outline.len().saturating_sub(2));
    let (mut at, mut misses) = (0, 0);
    while ring.len() >= 3 {
        let count = ring.len();
        at %= count;
        let (a, b, c) = (ring[(at + count - 1) % count], ring[at], ring[(at + 1) % count]);
        let area = turn(a, b, c);
        // No other corner in the triangle or on its edges, or the cut along `c`→`a` would leave the outline.
        let holds = |q: u32| {
            q != a && q != b && q != c && turn(a, b, q) >= 0.0 && turn(b, c, q) >= 0.0 && turn(c, a, q) >= 0.0
        };
        // A full turn round with no ear takes the next convex corner, and a second turn round any corner.
        let stuck = misses >= count;
        let ear =
            misses >= 2 * count || area == 0.0 || (area > 0.0 && (stuck || !ring.iter().any(|&q| holds(q))));
        if !ear {
            at += 1;
            misses += 1;
            continue;
        }
        if area >= min_area {
            triangles.push([a, b, c]);
        }
        if count == 3 {
            break;
        }
        ring.remove(at);
        misses = 0;
    }
    triangles
}

/// How many times [`river_ice`] halves an arc of a quarter turn or less: 8 triangles to it, so a chord falls short
/// of the round edge by at most half a percent of the radius (2 cm at 4 m).
const ARC_HALVINGS: u32 = 3;

/// The common edge of two stretches, from the bend to the crossing of the inner banks.
/// On a taper the bisector reaches one bank first, leaving a strip exclusive to the other.
#[derive(Clone, Copy)]
struct IceCut {
    inner: f32,
    crossing: [f32; 2],
    split: Option<[f32; 2]>,
}

/// A river's ice (M6 V6b): the shape its water's column is (`river_column`, a union of
/// round-ended stretches, each point's surface and width blended straight along them, a point held by more than one
/// taking the nearest's surface), as triangles each facing up:
///
/// - **Along each stretch** a flat polygon at the surface the stretch blends to, so its height is the column's: its
///   ends square to the stretch at its points' half widths, but on a bend's inner side, where the two stretches'
///   banks overlap, cut along the angle bisector to the first bank and along it to the banks' crossing.
/// - **At each bend** a flat fan at the bend point's height over the wedge outside it, where the nearest point of
///   both stretches is the bend point.
/// - **At each end** a flat half-disc fan beyond the point, the column's round end.
///
/// The banks cross about `half · tan(turn / 2)` back along each stretch. A stretch's two cuts share its length, the
/// earlier bend's first. A bend too sharp for what its stretches have left (on a river
/// with stretches as long as it is wide, past about 90°), or turned straight back, keeps square inner ends,
/// overlapping. There a body stands on the higher stretch's ice: exact on a level river, and on a falling one above
/// the column's height by at most what the river falls from the point before the bend to the point after it.
#[must_use]
pub fn river_ice(points: &[RiverPoint], min_area: f32) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let unit = |[x, z]: [f32; 2]| {
        let length = (x * x + z * z).sqrt();
        [x / length, z / length]
    };
    // Each stretch across the ground, its direction unit length, and its length: at least `MIN_STRETCH`.
    let ground = |pair: &[RiverPoint]| [pair[1].at[0] - pair[0].at[0], pair[1].at[2] - pair[0].at[2]];
    let along: Vec<[f32; 2]> = points.windows(2).map(|pair| unit(ground(pair))).collect();
    let lengths: Vec<f32> = points.windows(2).map(ground).map(|[x, z]| (x * x + z * z).sqrt()).collect();
    let across = |[x, z]: [f32; 2]| [-z, x];
    let dot = |a: [f32; 2], b: [f32; 2]| a[0] * b[0] + a[1] * b[1];
    let cross = |a: [f32; 2], b: [f32; 2]| a[0] * b[1] - a[1] * b[0];
    // Each bend's inner side (1 where it turns toward the stretches' `across`, −1 the other way) and where the inner
    // banks cross there, if its stretches have room for it: in point order, the stretch before keeping what the
    // cut at its start took (`taken`, a share of it), so its two cuts never pass each other.
    let mut bends: Vec<Option<IceCut>> = vec![None; points.len()];
    let mut taken = 0.0;
    for index in 1..points.len().saturating_sub(1) {
        let (a, b) = (along[index - 1], along[index]);
        let turn = dot(across(a), b);
        let inner = if turn > 0.0 { 1.0 } else { -1.0 };
        // A stretch's inner bank, through its points' half widths: where it is at `point`.
        let bank = |point: &RiverPoint, direction: [f32; 2]| {
            let half = point.width * 0.5 * inner;
            let side = across(direction);
            [point.at[0] + side[0] * half, point.at[2] + side[1] * half]
        };
        let (bend, before, after) = (&points[index], &points[index - 1], &points[index + 1]);
        let (near_a, near_b) = (bank(bend, a), bank(bend, b));
        let (far_a, far_b) = (bank(before, a), bank(after, b));
        let (to_a, to_b) =
            ([far_a[0] - near_a[0], far_a[1] - near_a[1]], [far_b[0] - near_b[0], far_b[1] - near_b[1]]);
        let between = [near_b[0] - near_a[0], near_b[1] - near_a[1]];
        // Where the banks cross, as shares of each stretch back and on from the bend: no number on a straight run,
        // where they never do. A turn straight back, or within a degree of it, has no cut.
        let denominator = cross(to_a, to_b);
        let (back, on) = (cross(between, to_b) / denominator, cross(between, to_a) / denominator);
        let available = 1.0 - taken;
        let fits = dot(a, b) > -1.0 + 1e-4 && back >= 0.0 && on >= 0.0 && back <= available && on <= 1.0;
        taken = 0.0;
        if !fits {
            continue;
        }
        let crossing = [near_a[0] + to_a[0] * back, near_a[1] + to_a[1] * back];
        let mut split = None;
        if (before.width != bend.width || after.width != bend.width)
            && (before.at[1] != bend.at[1] || after.at[1] != bend.at[1])
        {
            // Inside the overlap the nearer centreline is the one with the longer projection
            // away from the bend. Their difference is linear, so interpolate its zero along
            // the nearer stretch's bank, from the bend's square end to the crossing.
            let offset = |[x, z]: [f32; 2]| [x - bend.at[0], z - bend.at[2]];
            let difference = |point| dot(offset(point), [a[0] + b[0], a[1] + b[1]]);
            let far = difference(crossing);
            let bank = if far > 0.0 { near_b } else { near_a };
            let near = difference(bank);
            if near * far < 0.0 {
                let t = far / (far - near);
                let point =
                    [crossing[0] + t * (bank[0] - crossing[0]), crossing[1] + t * (bank[1] - crossing[1])];
                // A narrowing bank can take this cut farther along the opposite stretch.
                let from_bend = offset(point);
                if -dot(from_bend, a) > lengths[index - 1] * available || dot(from_bend, b) > lengths[index] {
                    continue;
                }
                taken = dot(from_bend, b) / lengths[index];
                split = Some(point);
            }
        }
        bends[index] = Some(IceCut { inner, crossing, split });
        taken = taken.max(on);
    }
    let mut mesh = IceMesh { min_area, ..IceMesh::default() };
    let mut outline: Vec<[f32; 2]> = Vec::new();
    for (stretch, &direction) in along.iter().enumerate() {
        let (from, to) = (&points[stretch], &points[stretch + 1]);
        let side = across(direction);
        // An end's corners, from the stretch's `across` side to the other: square, or cut on a bend's inner side.
        let end = |point: &RiverPoint, bend: Option<IceCut>, outline: &mut Vec<[f32; 2]>| {
            let half = point.width * 0.5;
            let [x, _, z] = point.at;
            let square = |sign: f32| [x + side[0] * half * sign, z + side[1] * half * sign];
            match bend {
                Some(IceCut { inner, crossing, split }) if inner > 0.0 => {
                    outline.push(crossing);
                    outline.extend(split);
                    outline.extend([[x, z], square(-1.0)]);
                }
                Some(IceCut { crossing, split, .. }) => {
                    outline.extend([square(1.0), [x, z]]);
                    outline.extend(split);
                    outline.push(crossing);
                }
                None => outline.extend([square(1.0), square(-1.0)]),
            }
        };
        outline.clear();
        end(from, bends[stretch], &mut outline);
        let far = outline.len();
        end(to, bends[stretch + 1], &mut outline);
        outline[far..].reverse();
        // Each corner at the surface the stretch blends to there, by its place along it: one plane.
        let height = |[x, z]: [f32; 2]| {
            let t = dot([x - from.at[0], z - from.at[2]], direction) / lengths[stretch];
            Vec3::new(x, from.at[1] + (to.at[1] - from.at[1]) * t, z)
        };
        // The strip past the nearer bank can make a tapered end concave.
        if [bends[stretch], bends[stretch + 1]].iter().flatten().any(|cut| cut.split.is_some()) {
            for [a, b, c] in outline_triangles(&outline, min_area) {
                mesh.triangle(
                    height(outline[a as usize]),
                    height(outline[b as usize]),
                    height(outline[c as usize]),
                );
            }
            continue;
        }
        let first = height(outline[0]);
        for pair in outline[1..].windows(2) {
            mesh.triangle(first, height(pair[0]), height(pair[1]));
        }
    }
    let flip = |[x, z]: [f32; 2]| [-x, -z];
    let mut rim = Vec::new();
    for (index, point) in points.iter().enumerate() {
        rim.clear();
        let before = index.checked_sub(1).map(|stretch| along[stretch]);
        let after = along.get(index).copied();
        match (before, after) {
            // A bend: the wedge outside it, from the first stretch's side through the way it turns away to the
            // second's. The side away from the turn; turning straight back, either, the wedge a half-disc ahead.
            (Some(a), Some(b)) => {
                // Straight on, or near enough that no wedge is wider than a sliver, there's none.
                let away = [a[0] - b[0], a[1] - b[1]];
                if away[0] * away[0] + away[1] * away[1] < 1e-12 {
                    continue;
                }
                let sign = if across(a)[0] * b[0] + across(a)[1] * b[1] > 0.0 { -1.0 } else { 1.0 };
                let [first, last] = [across(a), across(b)].map(|side| side.map(|value| value * sign));
                arc(first, unit(away), &mut rim);
                arc(unit(away), last, &mut rim);
            }
            // An end: the half-disc beyond it, round from one side through the way out to the other.
            (None, Some(out)) | (Some(out), None) => {
                let out = if before.is_none() { flip(out) } else { out };
                arc(across(out), out, &mut rim);
                arc(out, flip(across(out)), &mut rim);
            }
            (None, None) => {}
        }
        let half = point.width * 0.5;
        let [x, y, z] = point.at;
        let middle = Vec3::new(x, y, z);
        for pair in rim.windows(2) {
            let [p, q] = [pair[0], pair[1]].map(|[dx, dz]| Vec3::new(x + dx * half, y, z + dz * half));
            mesh.triangle(middle, p, q);
        }
    }
    (mesh.vertices, mesh.indices)
}

/// The directions round an arc from `from` to `to`, unit vectors at most a quarter turn apart, both included (bar
/// `from` when `out` already ends there), by halving it [`ARC_HALVINGS`] times: square roots and sums alone, so
/// every machine finds the same points.
fn arc(from: [f32; 2], to: [f32; 2], out: &mut Vec<[f32; 2]>) {
    fn halve(from: [f32; 2], to: [f32; 2], times: u32, out: &mut Vec<[f32; 2]>) {
        if times == 0 {
            out.push(to);
            return;
        }
        let [x, z] = [from[0] + to[0], from[1] + to[1]];
        let length = (x * x + z * z).sqrt();
        let middle = [x / length, z / length];
        halve(from, middle, times - 1, out);
        halve(middle, to, times - 1, out);
    }
    if out.last() != Some(&from) {
        out.push(from);
    }
    halve(from, to, ARC_HALVINGS, out);
}

/// A mesh's triangles as [`river_ice`] gathers them, each facing up, a sliver the physics world wouldn't take left
/// out.
#[derive(Default)]
struct IceMesh {
    min_area: f32,
    vertices: Vec<Vec3>,
    indices: Vec<[u32; 3]>,
}

impl IceMesh {
    fn triangle(&mut self, a: Vec3, b: Vec3, c: Vec3) {
        let normal = (b - a).cross(c - a);
        if normal.length_squared() < self.min_area * self.min_area {
            return;
        }
        let first = self.vertices.len() as u32;
        self.vertices.extend(if normal.y > 0.0 { [a, b, c] } else { [a, c, b] });
        self.indices.push([first, first + 1, first + 2]);
    }
}
