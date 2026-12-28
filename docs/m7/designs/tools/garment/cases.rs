//! Synthetic laws. The triangle counts are illustrative. No mesh is read.
use crate::{
    bind::{self, Method, Plan},
    cover::{self, Bounds, Direct, Draws, RailDraw, Span},
    moments::Law,
    Actor, Bucket, Cuts, Layer, Rail, Sample, B, Q, UNIT,
};

fn profile(n: usize, value: impl Fn(usize) -> u16) -> Cuts {
    std::array::from_fn(|i| if i < n { value(i) } else { 0 })
}

pub fn plain(n: usize) -> Sample {
    let buckets = (0..n)
        .map(|i| Bucket {
            triangles: 1,
            extent: Some((i as u8, i as u8)),
        })
        .collect();
    Sample {
        buckets,
        layers: Vec::new(),
        weight: 1,
    }
}

pub fn one(sample: Sample, cap: usize) -> Actor {
    Actor {
        cap,
        reserved: 0,
        rails: vec![Rail {
            start: true,
            mandatory: 0,
            samples: vec![sample],
        }],
    }
}

pub fn cuff() -> Actor {
    let mut s = plain(6);
    for (b, t) in s.buckets.iter_mut().zip([1, 4, 5, 5, 4, 1]) {
        b.triangles = t;
    }
    for i in 0..4 {
        s.layers.push(Layer::Single(
            i,
            profile(6, |j| if j == i as usize + 1 { Q / 2 } else { 0 }),
        ));
    }
    one(s, 3)
}

/// Two cuffs that fasten at either of two adjacent positions. Each
/// bucket represents one ring of 96 quads. The outward extent includes
/// both neighbors, so only the middle of three covered cells can hide.
pub fn sleeves() -> Actor {
    let rails = (0..2)
        .map(|r| {
            let samples = (0..2)
                .map(|fastening| {
                    let mut s = plain(8);
                    for (i, b) in s.buckets.iter_mut().enumerate() {
                        b.triangles = 192;
                        b.extent = Some((i.saturating_sub(1) as u8, (i + 1).min(7) as u8));
                    }
                    let center = 2 + 2 * r + fastening;
                    let t = profile(8, |i| match i.abs_diff(center) {
                        0 => Q,
                        1 => 224,
                        _ => 0,
                    });
                    s.layers.push(Layer::Single(r as u8, t));
                    s
                })
                .collect();
            Rail {
                start: r == 0,
                mandatory: 0,
                samples,
            }
        })
        .collect();
    Actor {
        cap: 3,
        reserved: 0,
        rails,
    }
}

fn peak(n: usize, center: usize, height: usize, slope: usize) -> Cuts {
    profile(n, |i| {
        height.saturating_sub(i.abs_diff(center) * slope + usize::from(i < center)) as u16
    })
}

fn pair(n: usize, id: u8, step: usize) -> Layer {
    let f = |i: usize| (224 * (i / step + 1) / n.div_ceil(step)) as u16;
    Layer::Pair(
        2 * id,
        profile(n, |i| f(i) + u16::from(id)),
        2 * id + 1,
        profile(n, |i| f(n - 1 - i) + u16::from(3 - id)),
    )
}

fn geometry(n: usize, rail: usize, coarse: bool) -> Sample {
    let mut s = plain(n);
    for (i, b) in s.buckets.iter_mut().enumerate() {
        let h = 113 * i + 173 * rail + 11;
        let wide = usize::from(h % 5 < 2);
        b.triangles = (36 + h % 139) as u32;
        b.extent = Some((i.saturating_sub(wide) as u8, (i + h % 2).min(n - 1) as u8));
        if coarse {
            if h % 13 < 2 {
                b.extent = None;
                b.triangles = 0;
            } else {
                b.triangles /= 4;
                b.extent = Some((i.saturating_sub(wide + 1) as u8, (i + 1).min(n - 1) as u8));
            }
        }
    }
    s
}

/// Primary state and a different LOD, with a shallower alternate lift.
pub fn outfit(
    n: usize,
    rails: usize,
    group: usize,
    layers: usize,
    cap: usize,
    reserved: usize,
) -> Actor {
    let rails = (0..rails)
        .map(|r| {
            let mut samples = Vec::new();
            for lod in 0..2 {
                let mut s = geometry(n, r, lod == 1);
                s.weight = [7, 3][lod];
                for a in 0..layers {
                    let center = ((2 * a + 1) * n / (2 * layers) + r % 3 + lod).min(n - 1);
                    let height = 165 + (23 * a + 41 * r + 7 * lod) % 90;
                    let slope = 33 + (11 * a + 17 * r) % 29;
                    s.layers
                        .push(Layer::Single(a as u8, peak(n, center, height, slope)));
                }
                samples.push(s);
            }
            Rail {
                start: r % group == 0,
                mandatory: 0,
                samples,
            }
        })
        .collect();
    Actor {
        cap,
        reserved,
        rails,
    }
}

pub fn long() -> Actor {
    let mut s = geometry(B, 0, false);
    for (a, c) in [3, 11, 20, 28].iter().enumerate() {
        s.layers
            .push(Layer::Single(a as u8, peak(B, *c, 241 - a * 3, 7)));
    }
    one(s, 3)
}

pub fn twins(n: usize, step: usize) -> Actor {
    let mut s = geometry(n, 7, false);
    s.layers = (0..4).map(|i| pair(n, i, step)).collect();
    one(s, 3)
}

pub fn shared(n: usize) -> Actor {
    let mut s = geometry(n, 11, false);
    s.layers = vec![
        Layer::Single(7, peak(n, 1, 235, 16)),
        Layer::Single(7, peak(n, n - 2, 202, 18)),
        Layer::Single(4, peak(n, n / 2, 177, 37)),
        pair(n, 0, 4),
    ];
    one(s, 3)
}

pub fn fixtures() -> Vec<(&'static str, Actor)> {
    vec![
        ("cuff", cuff()),
        ("sleeves", sleeves()),
        ("mobile", outfit(16, 2, 2, 2, 2, 0)),
        ("primary", outfit(24, 2, 2, 4, 3, 0)),
        ("street", outfit(20, 6, 3, 3, 14, 8)),
        ("coat", outfit(32, 12, 4, 4, 28, 14)),
        ("long", long()),
        ("shared", shared(B)),
        ("steps", twins(B, 4)),
        ("twins", twins(B, 1)),
    ]
}

pub fn compare(a: &Actor, product: bool) -> Plan<'_> {
    let p = bind::prepare(a, Law::Peaks).unwrap();
    let g = bind::prepare(a, Law::FirstGap).unwrap();
    assert_eq!(p.weights, g.weights);
    let adaptive = bind::prepare(a, Law::Adaptive).unwrap();
    assert_eq!(p.weights, adaptive.weights);
    let plan = bind::solve(&p, Method::Exact).unwrap();
    assert_eq!(plan, bind::solve(&p, Method::Dense).unwrap());
    if product {
        let brute = bind::prepare(a, Law::Product).unwrap();
        assert_eq!(p.weights, brute.weights);
        assert_eq!(plan, bind::solve(&brute, Method::Exact).unwrap());
    }
    plan
}

struct Level<'a> {
    sample: &'a Sample,
    start: bool,
    anchors: u32,
    direct: Direct,
    bounds: Bounds,
    draw: RailDraw,
}

pub struct Kit<'a> {
    levels: Vec<Level<'a>>,
    capacity: usize,
}

impl<'a> Kit<'a> {
    pub fn new(plan: &Plan<'a>, lod: usize) -> crate::Check<Self> {
        let a = plan.actor;
        let mut first = 0;
        let mut levels = Vec::with_capacity(a.rails.len());
        for (rail, &anchors) in a.rails.iter().zip(&plan.anchors) {
            let s = rail.samples.get(lod).ok_or("missing level")?;
            levels.push(Level {
                sample: s,
                start: rail.start,
                anchors,
                direct: Direct::new(s),
                bounds: Bounds::new(s),
                draw: RailDraw::new(s, first)?,
            });
            for b in &s.buckets {
                first = first.checked_add(b.triangles * 3).ok_or("physical end")?;
            }
        }
        Ok(Self {
            levels,
            capacity: a.cap - a.reserved,
        })
    }

    pub fn render<const TABLE: bool, const CARRY: bool>(&self, x: &[u16; 8]) -> Draws {
        let mut out = Draws::default();
        for l in &self.levels {
            if l.start {
                out.begin();
            }
            let cells = cover::coverage(l.sample, x);
            let mask = if TABLE {
                l.bounds.safe(cells)
            } else {
                l.direct.safe(cells)
            };
            let hidden = if CARRY {
                cover::anchored(mask, l.anchors)
            } else {
                cover::by_run(mask, l.anchors)
            };
            l.draw.emit(&mut out, hidden).unwrap();
        }
        assert!(out.used <= self.capacity);
        out
    }

    /// Rebuild ranges from individual cells and neighboring buckets.
    /// Independent of the masks, transposition, and endpoint tables.
    pub fn scalar(&self, x: &[u16; 8]) -> Vec<Span> {
        let mut out: Vec<Span> = Vec::new();
        let mut offset = 0;
        let mut chain = 0;
        for rail in &self.levels {
            if rail.start {
                chain = out.len();
            }
            let s = rail.sample;
            let includes = |j: u8| {
                let within = |axis: u8, t: &Cuts| {
                    let d = x[axis as usize];
                    d > 0 && d <= t[j as usize]
                };
                s.layers.iter().any(|l| match l {
                    Layer::Single(a, t) => within(*a, t),
                    Layer::Pair(a, u, b, v) => within(*a, u) && within(*b, v),
                })
            };
            let eligible: Vec<_> = s
                .buckets
                .iter()
                .map(|b| b.extent.is_some_and(|(l, r)| (l..=r).all(includes)))
                .collect();
            for (i, b) in s.buckets.iter().enumerate() {
                let end = offset + 3 * b.triangles;
                let hidden = (0..eligible.len()).any(|a| {
                    rail.anchors & (1 << a) != 0 && (a.min(i)..=a.max(i)).all(|j| eligible[j])
                });
                if !hidden && offset != end {
                    if out.len() > chain && out.last().unwrap().end == offset {
                        out.last_mut().unwrap().end = end;
                    } else {
                        out.push(Span { first: offset, end });
                    }
                }
                offset = end;
            }
        }
        out
    }
}

pub fn passes(plan: &Plan<'_>) {
    let levels: Vec<_> = (0..2).map(|lod| Kit::new(plan, lod).unwrap()).collect();
    for sample in 0..600 {
        let x = std::array::from_fn(|j| ((sample * (2 * j + 5) + 19 * j) % 258) as u16);
        // In this fixture depth, hull, main and motion share the main
        // LOD. The shadow can instead request the other level.
        let lod = sample / 30 % 2;
        for view in [lod, 1 - lod, lod, lod, lod] {
            let kit = &levels[view];
            let exact = kit.scalar(&x);
            let draw = kit.render::<true, true>(&x);
            assert_eq!(exact, draw.spans[..draw.used]);
            assert_eq!(draw, kit.render::<false, false>(&x));
        }
    }
    // A separate coarse holder represents three constituents.
    for hidden in 0..8 {
        let mut coarse = Draws::default();
        coarse
            .coarse(
                Span {
                    first: 90,
                    end: 141,
                },
                7,
                hidden,
            )
            .unwrap();
        assert_eq!(coarse.used, usize::from(hidden != 7));
    }
}

/// A different joint law. Adjacent axes lift together or in opposition,
/// missing measurements disable cover, and the LOD mixture also changes.
/// Columns are best singleton, retained singleton, greedy pair, optimum.
fn replay(plans: [&Plan<'_>; 4]) -> ([u64; 4], [usize; 4], [usize; 4]) {
    let a = plans[0].actor;
    let kits = plans.map(|p| [Kit::new(p, 0).unwrap(), Kit::new(p, 1).unwrap()]);
    let total: [u32; 2] = std::array::from_fn(|lod| {
        a.rails
            .iter()
            .flat_map(|r| &r.samples[lod].buckets)
            .map(|b| b.triangles)
            .sum()
    });
    let mut omitted = [0u64; 4];
    let mut fewer = [0; 4];
    let mut peak = [0; 4];
    let wave = |t: usize| {
        let u = t % 512;
        1 + u.min(511 - u) as u16
    };
    for i in 0..4096 {
        let mut x = [
            wave(i),
            wave(i + 31),
            wave(3 * i),
            wave(i + 256),
            0,
            0,
            0,
            0,
        ];
        if i % 37 == 0 {
            x[i / 37 % 4] = 0;
        }
        if i % 113 == 0 {
            x.fill(0);
        }
        let lod = (i / 23) % 2;
        let draws = kits.each_ref().map(|k| k[lod].render::<true, true>(&x));
        for span in &draws[1].spans[..draws[1].used] {
            assert!(draws[0].spans[..draws[0].used]
                .iter()
                .any(|old| old.first <= span.first && old.end >= span.end));
        }
        let saved = draws.each_ref().map(|d| {
            total[lod]
                - d.spans[..d.used]
                    .iter()
                    .map(|s| (s.end - s.first) / 3)
                    .sum::<u32>()
        });
        for j in 0..4 {
            omitted[j] += u64::from(saved[j]);
            fewer[j] += usize::from(saved[j] < saved[0]);
            peak[j] = peak[j].max(draws[j].used + a.reserved);
        }
    }
    assert_eq!(fewer[1], 0);
    (omitted, fewer, peak)
}

fn compare_retained(a: &Actor, exact: &Plan<'_>, report: bool) {
    let p = bind::prepare(a, Law::Peaks).unwrap();
    let single = bind::solve(&p, Method::Single).unwrap();
    let greedy = bind::solve(&p, Method::Greedy).unwrap();
    let mut locked = a.clone();
    for (rail, &anchors) in locked.rails.iter_mut().zip(&single.anchors) {
        rail.mandatory = anchors;
    }
    let kept = bind::solve(&bind::prepare(&locked, Law::Peaks).unwrap(), Method::Exact).unwrap();
    assert!(kept.reward >= single.reward && kept.reward <= exact.reward);
    if report {
        let states = bind::prepare(a, Law::Product).map(|r| r.states).ok();
        let direct = a
            .rails
            .iter()
            .flat_map(|r| &r.samples)
            .filter(|s| crate::moments::choose(s) == Law::Product)
            .count();
        let w = a.rails[0]
            .samples
            .iter()
            .map(|s| u128::from(s.weight))
            .sum::<u128>();
        let avg = |count| count as f64 / (UNIT * w) as f64;
        println!("cap={} worst={} signatures={states:?} direct_rows={direct} available={:.3} single={:.3} kept={:.3} greedy={:.3} exact={:.3} anchors={:08x?}",
            a.cap, exact.worst, avg(exact.available), avg(single.reward), avg(kept.reward), avg(greedy.reward), avg(exact.reward), exact.anchors);
    }
    if a.rails[0].samples.len() == 2 {
        let (omitted, fewer, peak) = replay([&single, &kept, &greedy, exact]);
        if report {
            println!("  replay omitted={omitted:?} fewer={fewer:?} peak={peak:?}");
        }
    }
}

/// A two-draw sleeve. The upper laws price uncertainty only. They
/// cannot authorize a runtime cut.
fn edge_check(shared: bool, report: bool) -> [u128; 4] {
    use crate::edge::{bracket, Edge};
    let [a0, a1] = bracket(
        B,
        223,
        Edge {
            axis: 0,
            keys: &[(0, 1000), (70, 6013), (162, 18457), (256, 26991)],
        },
        Edge {
            axis: 1,
            keys: &[(0, 34211), (91, 30001), (220, 10267), (256, 9107)],
        },
    )
    .unwrap();
    let [b0, b1] = bracket(
        B,
        223,
        Edge {
            axis: 2,
            keys: &[(0, 33373), (103, 37412), (195, 47231), (256, 55231)],
        },
        Edge {
            axis: if shared { 2 } else { 3 },
            keys: &[(0, 63791), (59, 59901), (230, 49222), (256, 45500)],
        },
    )
    .unwrap();
    let mut lower = geometry(B, 9, false);
    let mut upper = lower.clone();
    lower.layers = vec![a0, b0];
    upper.layers = vec![a1, b1];
    let inner = one(lower, 2);
    let outer = one(upper, 2);
    let p = compare(&inner, true);
    let q = compare(&outer, true);
    assert!(p.reward <= q.reward);
    let optimistic = bind::prepare(&outer, Law::FirstGap).unwrap();
    let upper_score = |mask: u32| {
        let mut reward = 0u128;
        for (l, row) in optimistic.weights[0].iter().enumerate() {
            for (h, &w) in row.iter().enumerate().skip(l) {
                if mask & cover::interval(l, h) != 0 {
                    reward += w;
                }
            }
        }
        reward
    };
    let ends = 1 | (1 << (B - 1));
    let other = (1..=B - 3)
        .map(|i| ends | (3 << i))
        .filter(|&mask| mask != p.anchors[0])
        .map(upper_score)
        .max()
        .unwrap();
    assert_eq!(other.max(upper_score(p.anchors[0])), q.reward);
    assert_eq!(other >= p.reward, shared);
    if report {
        let avg = |v| v as f64 / UNIT as f64;
        println!(
            "keys shared={shared} mask={:08x} inner={:.6} outer={:.6} alternative={:.6} regret_bound={:.6}",
            p.anchors[0],
            avg(p.reward),
            avg(q.reward),
            avg(other),
            avg(other.saturating_sub(p.reward))
        );
    }
    [u128::from(p.anchors[0]), p.reward, q.reward, other]
}

pub fn check() {
    edge_check(false, false);
    edge_check(true, false);
    for (name, a) in fixtures() {
        let plan = compare(&a, name != "twins");
        if name == "coat" {
            passes(&plan);
            compare_retained(&a, &plan, false);
        } else if name == "sleeves" {
            assert_eq!(plan.reward, 2 * 336 * UNIT);
            assert_eq!(plan.anchors, [0b00001101, 0b10110000]);
        } else if name == "cuff" {
            assert_eq!(plan.reward, 9 * UNIT);
        }
    }
}

#[cfg(not(test))]
pub fn report() {
    edge_check(false, true);
    edge_check(true, true);
    println!(
        "bytes sample={} layer={} bucket={} level={} bounds={} direct={} ends={} draws={}",
        size_of::<Sample>(),
        size_of::<Layer>(),
        size_of::<Bucket>(),
        size_of::<Level<'_>>(),
        size_of::<Bounds>(),
        size_of::<Direct>(),
        size_of::<RailDraw>(),
        size_of::<Draws>()
    );
    bind::report_storage();
    for (name, a) in fixtures() {
        let p = bind::prepare(&a, Law::Peaks).unwrap();
        let exact = bind::solve(&p, Method::Exact).unwrap();
        print!("{name} ");
        compare_retained(&a, &exact, true);
    }
}

#[cfg(not(test))]
pub fn proof() {
    for shared in [false, true] {
        let [mask, lower, upper, other] = edge_check(shared, false);
        println!("curve {} {mask} {lower} {upper} {other}", u8::from(shared));
    }
    let mut keep = outfit(5, 3, 2, 2, 4, 0);
    keep.rails[0].mandatory = 1 << 2;
    let actors = [
        ("cuff", cuff()),
        ("sleeves", sleeves()),
        ("keep", keep),
        ("shared", shared(8)),
        ("twins", twins(8, 4)),
        ("mobile", outfit(16, 2, 2, 2, 2, 0)),
    ];
    for (name, a) in actors {
        let plan = compare(&a, true);
        println!(
            "actor {name} {} {} {} {} {}",
            a.cap, a.reserved, plan.worst, plan.reward, plan.available
        );
        for ((rail, &anchor), &mask) in a.rails.iter().zip(&plan.anchors).zip(&plan.witness) {
            println!(
                "rail {} {} {} {}",
                u8::from(rail.start),
                rail.mandatory,
                anchor,
                mask
            );
            for s in &rail.samples {
                let n = s.buckets.len();
                print!("row {}", s.weight);
                for b in &s.buckets {
                    let (l, r) = b.extent.unwrap_or((255, 255));
                    print!(" {} {l} {r}", b.triangles);
                }
                println!();
                let thresholds = |t: &Cuts| {
                    for v in &t[..n] {
                        print!(" {v}");
                    }
                };
                for layer in &s.layers {
                    match layer {
                        Layer::Single(a, t) => {
                            print!("single {a}");
                            thresholds(t);
                        }
                        Layer::Pair(a, t, b, u) => {
                            print!("pair {a} {b}");
                            thresholds(t);
                            thresholds(u);
                        }
                    }
                    println!();
                }
            }
        }
    }
}
