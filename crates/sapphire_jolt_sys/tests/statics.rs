//! A cast hands over every part of a static set it touches: a part left out would be a hole in the ground, and one
//! too many only costs the caller a look.

mod common;

use common::{Held, Random, Statics, UPRIGHT, memory};
use sapphire_jolt_sys::*;

const HERE: Place = Place { position: [0.0; 3], rotation: UPRIGHT };

type Point = [f64; 3];

fn add(a: Point, b: Point) -> Point {
    std::array::from_fn(|i| a[i] + b[i])
}

fn scaled(a: Point, by: f64) -> Point {
    a.map(|x| x * by)
}

fn length(a: Point) -> f64 {
    a.iter().map(|x| x * x).sum::<f64>().sqrt()
}

fn wide(a: [f32; 3]) -> Point {
    a.map(f64::from)
}

fn narrow(a: Point) -> [f32; 3] {
    a.map(|x| x as f32)
}

/// `v` turned by a quaternion as the library takes it.
fn turned(rotation: [f32; 4], v: Point) -> Point {
    let q = rotation.map(f64::from);
    let norm = q.iter().map(|x| x * x).sum::<f64>().sqrt();
    let [x, y, z, w] = q.map(|part| part / norm);
    let cross = |a: Point, b: Point| {
        [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
    };
    let axis = [x, y, z];
    let twice = scaled(cross(axis, v), 2.0);
    add(add(v, scaled(twice, w)), cross(axis, twice))
}

fn direction(random: &mut Random) -> Point {
    loop {
        let way: Point = std::array::from_fn(|_| random.between(-1.0, 1.0));
        let size = length(way);
        if (0.1..1.0).contains(&size) {
            return scaled(way, 1.0 / size);
        }
    }
}

/// A shape, and a point under its surface or, for a ray, the point it is.
fn mover(random: &mut Random) -> (Convex, Point) {
    let mut size = |low: f64, high: f64| random.between(low, high) as f32;
    let (shape, size) = match size(0.0, 4.0) as u32 {
        0 => (SHAPE_SPHERE, [0.0; 3]),
        1 => (SHAPE_SPHERE, [size(0.02, 2.0), 0.0, 0.0]),
        2 => (SHAPE_CAPSULE, [size(0.0, 1.5), size(0.02, 1.0), 0.0]),
        _ => (SHAPE_BOX, [size(0.02, 1.5), size(0.02, 1.5), size(0.02, 1.5)]),
    };
    let [a, b, _] = size.map(f64::from);
    let out = direction(random);
    let under = match shape {
        SHAPE_SPHERE => scaled(out, a),
        SHAPE_CAPSULE => add(scaled(out, b), [0.0, a * out[1].signum(), 0.0]),
        _ => {
            std::array::from_fn(|i| f64::from(size[i]) * out[i].signum() * random.between(0.0, 1.0).powf(0.2))
        }
    };
    // A tenth of the way in, which is more than a place's rounding far out.
    (Convex { size, shape }, scaled(under, 0.9))
}

/// Casts aimed so that a point of the mover lands on a point of one part exactly where the cast ends, from near and
/// far. Each must hand that part over.
fn aim(set: &Statics, parts: &[(u32, u32, [Point; 3])], casts: u32, longest: f64, random: &mut Random) {
    for turn in 0..casts {
        let (entry, triangle, corners) = parts[(random.unit() * parts.len() as f64) as usize % parts.len()];
        // On a corner, on an edge or inside.
        let (mut u, mut v) = (random.unit(), random.unit());
        if u + v > 1.0 {
            (u, v) = (1.0 - u, 1.0 - v);
        }
        match turn % 5 {
            0 => (u, v) = (0.0, 0.0),
            1 => v = 0.0,
            2 => v = 1.0 - u,
            _ => {}
        }
        let to: Point =
            std::array::from_fn(|i| corners[0][i] * (1.0 - u - v) + corners[1][i] * u + corners[2][i] * v);
        let (shape, under) = mover(random);
        let rotation = random.rotation();
        let still = turn % 7 == 0 && shape.size[0] != 0.0;
        let way = if still { 0.0 } else { random.between(0.0, 1.0).powi(3) * longest };
        let along = direction(random);
        let from = add(to, scaled(add(turned(rotation, under), scaled(along, way)), -1.0));
        let cast = Cast {
            shape,
            place: Place { position: narrow(from), rotation },
            direction: if still { [0.0; 3] } else { narrow(along) },
            reach: way as f32,
            take: 1,
            leave: 0,
            all: u32::from(turn % 2 == 0),
            depth: 0,
        };
        let mut found = false;
        set.cast(&cast, &mut |e, t| {
            found |= (e, t) == (entry, triangle);
            cast.reach
        })
        .unwrap();
        assert!(found, "{turn}: {cast:?} at {to:?} of entry {entry}, triangle {triangle}, {corners:?}");
    }
}

fn mesh_parts(
    entry: u32,
    vertices: &[[f32; 3]],
    triangles: &[[u32; 3]],
    place: &Place,
) -> Vec<(u32, u32, [Point; 3])> {
    let put = |v: u32| add(turned(place.rotation, wide(vertices[v as usize])), wide(place.position));
    triangles.iter().enumerate().map(|(t, corners)| (entry, t as u32, corners.map(put))).collect()
}

/// Loose triangles of any size and any thinness, `spread` metres apart.
fn soup(count: u32, spread: f64, sizes: [f64; 2], random: &mut Random) -> (Vec<[f32; 3]>, Vec<[u32; 3]>) {
    let mut vertices = Vec::new();
    let mut triangles = Vec::new();
    while triangles.len() < count as usize {
        let centre: Point = std::array::from_fn(|_| random.between(-spread, spread));
        let size = sizes[0] * (sizes[1] / sizes[0]).powf(random.unit());
        let corners = [0; 3].map(|_| narrow(add(centre, scaled(direction(random), size))));
        let first = vertices.len() as u32;
        vertices.extend(corners);
        triangles.push([first, first + 1, first + 2]);
    }
    (vertices, triangles)
}

#[test]
fn every_part_a_cast_touches_is_handed_over() {
    let mut random = Random(1);
    for (spread, sizes, at, longest) in [
        (4.0, [0.05, 3.0], [0.0; 3], 20.0),
        // Far out, and seen from far off.
        (40.0, [0.2, 9.0], [7000.0, -300.0, -8000.0], 400.0),
        // Small ones across kilometres, which the stored steps of one mesh can't tell apart.
        (5000.0, [0.01, 1.0], [0.0; 3], 30.0),
    ] {
        let place = Place { position: at, rotation: random.rotation() };
        let (vertices, triangles) = soup(400, spread, sizes, &mut random);
        let mesh = Held::mesh(&vertices, &triangles).unwrap();
        let set = Statics::try_new(&[(&mesh, place, 1)]).unwrap();
        // The set keeps what it's made of.
        drop(mesh);
        aim(&set, &mesh_parts(0, &vertices, &triangles, &place), 20_000, longest, &mut random);
    }
}

/// The smallest and the thinnest triangles, which Jolt's mesh won't take as they are.
#[test]
fn slivers_and_specks_are_kept() {
    let mut random = Random(2);
    let mut vertices = Vec::new();
    let mut triangles = Vec::new();
    for index in 0..60_u32 {
        let at: Point = std::array::from_fn(|_| random.between(-3.0, 3.0));
        let (long, thin) =
            [(1.0, 1.0e-6), (2.0e-4, 2.0e-4), (3.0, 1.0e-4), (1.0e-3, 1.0e-3)][index as usize % 4];
        for corner in [[0.0; 3], [long, 0.0, 0.0], [long * 0.4, thin, 0.0]] {
            vertices.push(narrow(add(at, corner)));
        }
        triangles.push([index * 3, index * 3 + 1, index * 3 + 2]);
    }
    // And beside a triangle kilometres wide, whose steps swallow them all.
    for wide in [false, true] {
        if wide {
            vertices.extend([[-6.0e3, -9.0, -6.0e3], [6.0e3, -9.0, -6.0e3], [0.0, -9.0, 6.0e3]]);
            triangles.push([180, 181, 182]);
        }
        let mesh = Held::mesh(&vertices, &triangles).unwrap();
        let set = Statics::try_new(&[(&mesh, HERE, 1)]).unwrap();
        aim(&set, &mesh_parts(0, &vertices, &triangles, &HERE), 20_000, 5.0, &mut random);
    }
}

/// Shapes that leave a tree of triangles as deep and uneven as they can: Jolt walks it on a stack of a fixed size.
#[test]
fn a_mesh_of_uneven_triangles_is_walked_whole() {
    let mut random = Random(3);
    let shrinking = |ratio: f64, count: u32| {
        let mut vertices = Vec::new();
        for index in 0..count {
            let size = 5.0e3 * ratio.powi(index as i32);
            vertices.extend([[size, 0.0, 0.0], [size, size, 0.0], [size, 0.0, size]].map(narrow));
        }
        vertices
    };
    // One plane in fans, all on one spot, and sizes that fall by a steady ratio.
    let fan = (0..3000_u32)
        .flat_map(|index| {
            let along = f64::from(index) * 1.0e-3;
            [[0.0; 3], [100.0, along, 0.0], [100.0, along + 1.0e-3, 0.0]].map(narrow)
        })
        .collect();
    let stacked = (0..2000).flat_map(|_| [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]]).collect();
    for vertices in
        [fan, stacked, shrinking(0.5, 20), shrinking(0.9, 130), shrinking(0.98, 600), shrinking(0.998, 5000)]
    {
        let vertices: Vec<[f32; 3]> = vertices;
        let triangles: Vec<[u32; 3]> =
            (0..vertices.len() as u32 / 3).map(|t| [t * 3, t * 3 + 1, t * 3 + 2]).collect();
        let mesh = Held::mesh(&vertices, &triangles).unwrap();
        let set = Statics::try_new(&[(&mesh, HERE, 1)]).unwrap();
        aim(&set, &mesh_parts(0, &vertices, &triangles, &HERE), 1500, 50.0, &mut random);
    }
}

/// A grid that isn't square, with holes, and its triangles numbered as the engine numbers them: two a square, row by
/// row.
#[test]
fn a_fields_squares_are_handed_over_and_its_holes_are_not() {
    let mut random = Random(4);
    let field = Field { spacing: 0.75, columns: 38, rows: 21, height_min: -3.0, height_max: 5.0 };
    let (columns, rows) = (field.columns, field.rows);
    let heights: Vec<u16> = (0..columns * rows).map(|_| random.between(20_000.0, 32_000.0) as u16).collect();
    let squares = (columns - 1) * (rows - 1);
    let mut holes = vec![0_u32; squares.div_ceil(32) as usize];
    for square in 0..squares {
        if random.unit() < 0.15 {
            holes[square as usize / 32] |= 1 << (square % 32);
        }
    }
    let is_hole = |square: u32| holes[square as usize / 32] >> (square % 32) & 1 == 1;
    let place = Place { position: [120.0, 7.0, -65.0], rotation: random.rotation() };
    let corner = |column: u32, row: u32| {
        let step = f64::from(heights[(row * columns + column) as usize]) / 65_535.0;
        let height = f64::from(field.height_min) + step * f64::from(field.height_max - field.height_min);
        let local = [f64::from(column) * 0.75, height, f64::from(row) * 0.75];
        add(turned(place.rotation, local), wide(place.position))
    };
    let shape = Held::field(&field, &heights, &holes).unwrap();
    let set = Statics::try_new(&[(&shape, place, 1)]).unwrap();
    drop(shape);

    // Everywhere at once, for which triangles there are.
    let all = Cast {
        shape: Convex { size: [100.0, 0.0, 0.0], shape: SHAPE_SPHERE },
        place: Place { position: narrow(corner(19, 10)), rotation: UPRIGHT },
        take: 1,
        ..Cast::default()
    };
    let mut found = Vec::new();
    set.cast(&all, &mut |entry, triangle| {
        assert_eq!(entry, 0);
        found.push(triangle);
        f32::MAX
    })
    .unwrap();
    found.sort_unstable();
    let there: Vec<u32> = (0..squares * 2).filter(|triangle| !is_hole(triangle / 2)).collect();
    assert_eq!(found, there, "each square's two, and none of a hole's");

    // Its diagonal runs from its least corner to its greatest.
    let parts: Vec<_> = there
        .iter()
        .map(|&triangle| {
            let (column, row) = (triangle / 2 % (columns - 1), triangle / 2 / (columns - 1));
            let ([a, b], [c, d]) = (
                [corner(column, row), corner(column, row + 1)],
                [corner(column + 1, row), corner(column + 1, row + 1)],
            );
            (0, triangle, if triangle % 2 == 0 { [a, b, d] } else { [a, d, c] })
        })
        .collect();
    aim(&set, &parts, 40_000, 60.0, &mut random);
}

/// A set's boxes, spheres and capsules, among meshes, by their groups.
#[test]
fn a_cast_meets_the_groups_it_takes_and_counts_them() {
    let mut random = Random(5);
    let shapes = [
        Held::convex(SHAPE_BOX, [0.5, 0.5, 0.5]).unwrap(),
        Held::convex(SHAPE_SPHERE, [0.5, 0.0, 0.0]).unwrap(),
        Held::convex(SHAPE_CAPSULE, [0.5, 0.4, 0.0]).unwrap(),
        Held::mesh(&[[-0.5, 0.0, -0.5], [0.5, 0.0, -0.5], [0.0, 0.0, 0.5]], &[[0, 1, 2]]).unwrap(),
    ];
    let place = |index: usize| Place { position: [index as f32 * 3.0, 0.0, 0.0], rotation: UPRIGHT };
    let entries: Vec<_> =
        (0..200).map(|index| (&shapes[index % 4], place(index), 1 << (index % 3) | 1 << 31)).collect();
    let set = Statics::try_new(&entries).unwrap();
    for _ in 0..500 {
        let first = (random.unit() * 200.0) as usize;
        let (take, leave) = ((random.unit() * 8.0) as u32, (random.unit() * 8.0) as u32);
        let cast = Cast {
            shape: Convex { size: [0.1, 0.0, 0.0], shape: SHAPE_SPHERE },
            place: Place { position: [first as f32 * 3.0 - 1.5, 0.0, 0.0], rotation: UPRIGHT },
            direction: [1.0, 0.0, 0.0],
            reach: 30.0,
            take,
            leave,
            all: 0,
            depth: 0,
        };
        let mut found = Vec::new();
        let tested = set.cast(&cast, &mut |entry, triangle| {
            assert_eq!(triangle, if entry % 4 == 3 { 0 } else { NO_TRIANGLE });
            found.push(entry);
            cast.reach
        });
        let met: Vec<u32> = (first..200.min(first + 10))
            .map(|index| index as u32)
            .filter(|index| take >> (index % 3) & 1 == 1 && leave >> (index % 3) & 1 == 0)
            .collect();
        let count = found.len() as u32;
        found.sort_unstable();
        assert_eq!(found, met, "{cast:?}");
        assert_eq!(tested, Ok(count));

        // The nearest first, and nothing after the caller has had enough.
        if let Some(&nearest) = met.first() {
            let mut met = Vec::new();
            set.cast(&cast, &mut |entry, _| {
                met.push(entry);
                -1.0
            })
            .unwrap();
            assert_eq!(met, [nearest]);
        }
    }
}

/// What a cast hands over, and in what order, comes from the entries alone: not from the sets made before, nor from
/// the thread.
#[test]
fn two_sets_of_the_same_entries_answer_alike() {
    let mut random = Random(6);
    let (vertices, triangles) = soup(500, 6.0, [0.1, 2.0], &mut random);
    let build = || {
        let mesh = Held::mesh(&vertices, &triangles).unwrap();
        let ball = Held::convex(SHAPE_SPHERE, [0.4, 0.0, 0.0]).unwrap();
        let mut entries = vec![(&mesh, HERE, 1)];
        for index in 0..64_u8 {
            let along = |shift: u8| f32::from(index >> shift & 3) * 3.0 - 4.5;
            entries.push((&ball, Place { position: [along(0), along(2), along(4)], rotation: UPRIGHT }, 1));
        }
        Statics::try_new(&entries).unwrap()
    };
    let answers = |set: &Statics| {
        let mut random = Random(7);
        let mut all = Vec::new();
        for _ in 0..500 {
            let (shape, _) = mover(&mut random);
            let from: Point = std::array::from_fn(|_| random.between(-7.0, 7.0));
            let cast = Cast {
                shape,
                place: Place { position: narrow(from), rotation: random.rotation() },
                direction: narrow(direction(&mut random)),
                reach: 8.0,
                take: 1,
                leave: 0,
                all: 0,
                depth: 0,
            };
            let mut reach = cast.reach;
            let tested = set.cast(&cast, &mut |entry, triangle| {
                all.push((entry, triangle));
                reach *= 0.9;
                reach
            });
            all.push((u32::MAX, tested.unwrap()));
        }
        all
    };
    let first = build();
    let expected = answers(&first);
    let _between: Vec<_> = (0..5).map(|_| build()).collect();
    let second = build();
    // A set is a plain pointer to what never changes, which every thread may read.
    let address = second.0 as usize;
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                let set = std::mem::ManuallyDrop::new(Statics(address as *const Set));
                assert!(answers(&set) == expected);
            });
        }
    });
}

#[test]
fn a_released_set_gives_its_memory_back() {
    common::start();
    // Other tests of this binary run beside it, so it asks a process of its own.
    if std::env::var_os("SAPPHIRE_JOLT_ALONE").is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "a_released_set_gives_its_memory_back"])
            .env("SAPPHIRE_JOLT_ALONE", "1")
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stdout));
        return;
    }
    let mut random = Random(8);
    let before = memory();
    for _ in 0..20 {
        let (vertices, triangles) = soup(200, 900.0, [0.01, 2.0], &mut random);
        let mesh = Held::mesh(&vertices, &triangles).unwrap();
        let first = Statics::try_new(&[(&mesh, HERE, 1), (&mesh, HERE, 2)]).unwrap();
        let second = Statics::try_new(&[(&mesh, HERE, 3)]).unwrap();
        drop(first);
        drop(mesh);
        second.cast(&Cast { place: HERE, reach: 1.0, take: 1, ..Cast::default() }, &mut |_, _| 1.0).unwrap();
    }
    let after = memory();
    assert!(after.allocations > before.allocations + 100);
    assert_eq!(after.allocations - before.allocations, after.frees - before.frees);
}
