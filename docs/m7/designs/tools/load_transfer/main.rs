#![forbid(unsafe_code)]
//! Host-only I/O and timing. The contact library does not use these modules.
use load_transfer::{certify::*, dynamics, episode::*, math::V, scene::*, search::*};
use std::{
    hint::black_box,
    io::{self, BufRead, Write},
    mem::size_of,
    time::Instant,
};

const ROUTES: [Route; 3] = [Route::Direct, Route::Table, Route::Cancel];
fn replay(route: Route, cache: bool, mut output: impl FnMut(Frame)) {
    let mut book = Ledger::new(route);
    let mut stage = Stage::bind(route).unwrap();
    let mut window = cache.then(Window::default);
    for _ in 0..=LAST {
        let r = book.confirm(route).unwrap();
        let f = match &mut window {
            Some(w) => w.advance(&mut stage, r),
            None => stage.advance(r),
        };
        output(f.unwrap());
    }
}

// Only emit once every sample of this hypothetical material has passed.
fn grip_limit() {
    use load_transfer::grip_limit::{braking_gap, check_tick};
    let mut changes = Vec::new();
    for tick in 0..=LAST {
        let proof = check_tick(Route::Direct, tick, [500, 466]).unwrap();
        if !proof.rebalanced {
            continue;
        }
        let mut pads = [[0; 3]; 4];
        let mut count = 0;
        for (site, force) in proof.field.problem.sites.iter().zip(proof.field.field) {
            if (22..=25).contains(&site.id) {
                pads[usize::from(site.id - 22)] = force;
                count += 1;
            }
        }
        assert_eq!(count, 4);
        changes.push(format!(r#"{{"tick":{tick},"pads_un":{pads:?}}}"#));
    }
    let gap = braking_gap(465).unwrap();
    assert!(gap > 0);
    println!(
        r#"{{"schema":"sapphire.grip-limit.v1","gap465":{gap},"mu_milli":466,"changes":[{}]}}"#,
        changes.join(",")
    );
}

fn summary() {
    let mut accepted = 0;
    let mut bridge = 0;
    let mut force = 0;
    let mut moment = 0;
    let mut sites = 0;
    let mut peak_sites = 0;
    for route in ROUTES {
        dynamics::preflight(route, fixture(route).mu).unwrap();
        let mut primary = Vec::new();
        replay(route, false, |f| primary.push(f));
        replay(route, true, |f| {
            let i = usize::from(f.tick);
            assert_eq!(primary[i], f);
            if i > 0 {
                let a = &primary[i - 1].field;
                let b = &f.field;
                if affine_bridge(&a.problem, &a.field, &b.problem, &b.field).unwrap() {
                    bridge += 1;
                }
            }
            accepted += 1;
            peak_sites = peak_sites.max(f.field.problem.ns);
            sites += f.field.problem.ns;
            force = force.max(f.proof.max_force);
            moment = moment.max(f.proof.max_moment);
        });
    }
    println!(
        concat!(
            "{{\"frames\":{},\"sites\":{},\"peak_sites\":{},\"max_force_un\":{},",
            "\"max_moment_fnm\":{},\"affine_certificates\":{},\"pairs\":{},",
            "\"bytes\":{{\"ledger\":{},\"receipt\":{},\"stage\":{},\"sample\":{},",
            "\"problem\":{},\"witness\":{},\"frame\":{},\"window\":{},\"search_scratch\":{}}}}}"
        ),
        accepted,
        sites,
        peak_sites,
        force,
        moment,
        bridge,
        accepted - 3,
        size_of::<Ledger>(),
        size_of::<Receipt>(),
        size_of::<Stage>(),
        size_of::<Sample>(),
        size_of::<Problem>(),
        size_of::<Witness>(),
        size_of::<Frame>(),
        size_of::<Window>(),
        size_of::<Scratch>()
    );
}

fn batch(cache: bool, repeats: usize) -> usize {
    for _ in 0..repeats {
        for route in ROUTES {
            replay(black_box(route), cache, |f| {
                black_box(f);
            });
        }
    }
    repeats * ROUTES.len() * (usize::from(LAST) + 1)
}

fn benchmark() {
    const REPS: usize = 4;
    let mut ns = [[0u128; 13]; 2];
    let mut check = [0u128; 13];
    for pass in 0..15 {
        for i in [pass % 2, 1 - pass % 2] {
            let start = Instant::now();
            batch(i == 1, REPS);
            let elapsed = start.elapsed().as_nanos();
            if pass >= 2 {
                ns[i][pass - 2] = elapsed;
            }
        }
        let start = Instant::now();
        for _ in 0..REPS {
            for route in ROUTES {
                black_box(dynamics::preflight(black_box(route), fixture(route).mu)).unwrap();
            }
        }
        if pass >= 2 {
            check[pass - 2] = start.elapsed().as_nanos();
        }
    }
    println!(
        concat!(
            "{{\"clock\":\"single thread elapsed ns\",\"frames_per_batch\":{},",
            "\"direct\":{:?},\"window\":{:?},\"preflight\":{:?},\"takes_per_batch\":{}}}"
        ),
        REPS * 3 * (usize::from(LAST) + 1),
        ns[0],
        ns[1],
        check,
        REPS * 3
    );
}

fn frame(out: &mut impl Write, f: &Frame) -> io::Result<()> {
    let s = f.schedule;
    let inv = f.inventory;
    let c = f.pose.cup;
    write!(
        out,
        concat!(
            "{{\"tick\":{},\"action\":{:?},\"custody\":\"{:?}\",\"location\":\"{:?}\",",
            "\"owner\":\"{:?}\",\"inventory\":{:?},\"sequence\":{},\"shares\":{:?},",
            "\"share_units\":{:?},\"grip_units\":[{},{}],\"table_units\":{},",
            "\"surface_kg\":{:?},\"pending_kg\":{:?},",
            "\"cup\":{{\"p\":{:?},\"yaw_cs\":[{:?},{:?}]}},\"actors\":["
        ),
        f.tick,
        s.action,
        inv.custodian,
        inv.place,
        f.owner,
        inv.count,
        inv.sequence,
        s.shares.map(|x| x as f64 / DEN as f64),
        s.shares,
        s.units[0],
        s.units[1],
        s.units[2],
        f.surface.map(|v| v as f64 / LOAD_DEN as f64 / 1000.),
        f.pending.map(|v| v as f64 / LOAD_DEN as f64 / 1000.),
        c.p.array(),
        c.c,
        c.s
    )?;
    for (id, actor) in f.pose.actors.iter().enumerate() {
        if id > 0 {
            write!(out, ",")?;
        }
        write!(out, "{{\"com\":{:?},\"shift_m\":{:?},\"joints\":{{", actor.center().array(), actor.shift)?;
        for (i, name) in JOINTS.iter().enumerate() {
            if i > 0 {
                write!(out, ",")?;
            }
            write!(out, "{:?}:{:?}", name, actor.joint[i].array())?;
        }
        write!(out, "}},\"joint_torque_Nm\":{{")?;
        for (k, &axis) in dynamics::AXES.iter().enumerate() {
            if k > 0 {
                write!(out, ",")?;
            }
            write!(out, "{:?}:{:?}", JOINTS[axis], f.joint[id][k].array())?;
        }
        let pad = f.pads[id];
        write!(
            out,
            "}},\"grip\":{{\"hinges\":{:?},\"centers\":{:?},\"radius_m\":{}}}}}",
            pad.hinges.map(V::array),
            pad.centers.map(V::array),
            PAD_RADIUS
        )?;
    }
    write!(out, "],\"demand\":[")?;
    let p = &f.field.problem;
    for (i, body) in p.bodies.iter().enumerate() {
        if i > 0 {
            write!(out, ",")?;
        }
        write!(
            out,
            "{{\"c_nm\":{:?},\"force_un\":{:?},\"torque_fnm\":{:?}}}",
            body.c, body.force, body.moment
        )?;
    }
    write!(out, "],\"contacts\":[")?;
    for (i, site) in p.sites[..p.ns].iter().enumerate() {
        if i > 0 {
            write!(out, ",")?;
        }
        let feature = match site.id {
            1..=4 | 9..=12 => "sole_l",
            5..=8 | 13..=16 => "sole_r",
            17 => "elbow_l",
            18..=25 => "hand_r",
            26 => "counter",
            _ => unreachable!(),
        };
        write!(
            out,
            concat!(
                "{{\"id\":{},\"body\":{},\"other\":{},\"feature\":{:?},",
                "\"p\":{:?},\"n\":{:?},\"direction\":{:?},\"f\":{:?},\"mu\":{:?},\"cap_n\":{:?}}}"
            ),
            site.id,
            site.body,
            if site.other == WORLD { -1 } else { i32::from(site.other) },
            feature,
            (V::from(site.p) / 1e9).array(),
            V::from(site.n).unit().array(),
            site.n,
            (V::from(f.field.field[i]) / 1e6).array(),
            f64::from(site.mu) / 1000.,
            f64::from(site.cap) / 1e6
        )?;
    }
    write!(out, "]}}")
}

fn trace(out: &mut impl Write, cached: bool) -> io::Result<()> {
    let b = fixture(Route::Direct);
    write!(
        out,
        concat!(
            "{{\"schema\":\"sapphire.load-transfer.v1\",\"hz\":60,",
            "\"frame\":\"right-handed, y up, x Maren to resident, z across counter\",",
            "\"units\":{{\"p\":\"m\",\"f\":\"N on body, opposite on other, -1 world\",",
            "\"c_nm\":\"nm\",\"force_un\":\"micro N\",\"torque_fnm\":\"femto N m about c_nm\"}},",
            "\"actors\":[\"Maren\",\"Resident\"],\"actor_ids\":{:?},",
            "\"segment_g\":{:?},\"item\":{{\"id\":{},\"incarnation\":{},\"name\":\"cup\",",
            "\"body\":2,\"mass_kg\":2,\"half_extent_m\":{:?}}},",
            "\"table\":{{\"center\":[0,0.99,0],\"half_extent_m\":[0.31,0.03,0.36],",
            "\"pedestal_center\":[0,0.48,0],\"pedestal_half_extent_m\":[0.075,0.48,0.25]}},",
            "\"share_den\":{},\"load_order\":[\"Maren L\",\"Maren R\",\"Resident L\",",
            "\"Resident R\",\"elbow\",\"counter\"],\"takes\":["
        ),
        b.members,
        GRAMS,
        b.object,
        b.incarnation,
        HALF.array(),
        DEN
    )?;
    for (i, route) in ROUTES.into_iter().enumerate() {
        if i > 0 {
            write!(out, ",")?;
        }
        let mu = fixture(route).mu[1];
        let gap = dynamics::solo(mu).unwrap();
        let (name, direct, reason) = match route {
            Route::Direct => ("dry", "verified", "validated transfer into a dry hand"),
            Route::Table => ("wet", "denied", "receiver cannot carry the static load alone"),
            Route::Cancel => ("cancel", "cancelled", "resident withdraws during speech"),
        };
        assert_eq!(gap > 0, route == Route::Table);
        dynamics::preflight(route, fixture(route).mu).unwrap();
        if route == Route::Table {
            assert!(matches!(
                dynamics::preflight(Route::Direct, fixture(route).mu),
                Err(dynamics::Review::SoloDenied { actor: 1, tick: 193, .. })
            ));
        }
        write!(
            out,
            concat!(
                "{{\"name\":{:?},\"direct\":{:?},\"reason\":{:?},",
                "\"receiver_mu\":{:?},\"receiver_limit_n\":{:?},\"solo_gap_n\":{:?},\"frames\":["
            ),
            name,
            direct,
            reason,
            f64::from(mu) / 1000.,
            f64::from(mu) * 0.05,
            gap as f64 / 1e15
        )?;
        let mut book = Ledger::new(route);
        let mut stage = Stage::bind(route).unwrap();
        let mut window = cached.then(Window::default);
        for t in 0..=LAST {
            if t > 0 {
                write!(out, ",")?;
            }
            let r = book.confirm(route).unwrap();
            let f = match &mut window {
                Some(w) => w.advance(&mut stage, r),
                None => stage.advance(r),
            }
            .unwrap();
            frame(out, &f)?;
        }
        write!(out, "]}}")?;
    }
    writeln!(out, "]}}")
}

// One integer row per test. Host parsing stays outside the step.
fn probe(line: &str, scratch: &mut Scratch, reference: bool) -> Option<()> {
    let mut parts = line.split_ascii_whitespace();
    macro_rules! read {
        () => {
            parts.next()?.parse().ok()?
        };
    }
    let mut p = Problem { nb: read!(), ns: read!(), ..Problem::default() };
    let limit = read!();
    for b in p.bodies.get_mut(..p.nb)? {
        for x in &mut b.c {
            *x = read!();
        }
        for x in &mut b.force {
            *x = read!();
        }
        for x in &mut b.moment {
            *x = read!();
        }
    }
    for s in p.sites.get_mut(..p.ns)? {
        s.id = read!();
        s.body = read!();
        s.other = read!();
        for x in &mut s.p {
            *x = read!();
        }
        for x in &mut s.n {
            *x = read!();
        }
        s.mu = read!();
        s.cap = read!();
    }
    let mut supplied = Witness::default();
    for x in supplied[..p.ns].iter_mut().flatten() {
        *x = read!();
    }
    let mut axis = Dual::default();
    for x in axis[..p.nb].iter_mut().flatten() {
        *x = read!();
    }
    if parts.next().is_some() {
        return None;
    }
    let ok = p.verify(&supplied).is_ok();
    let gap = p.gap(&axis).ok()?;
    let (proof, steps) =
        if reference { scratch.reference(&p, limit) } else { scratch.solve(&p, limit) }.ok()?;
    print!("{{\"ok\":{ok},\"gap\":{gap},\"steps\":{steps},");
    match proof {
        Proof::Feasible(field) => println!("\"status\":\"feasible\",\"field\":{:?}}}", &field[..p.ns]),
        Proof::Impossible(y) => println!("\"status\":\"impossible\",\"axis\":{:?}}}", &y[..p.nb]),
        Proof::Unknown => println!("\"status\":\"unknown\"}}"),
    }
    Some(())
}

fn main() -> io::Result<()> {
    match std::env::args().nth(1).as_deref() {
        Some(mode @ ("--trace" | "--trace-window")) => {
            let mut stream = io::BufWriter::new(io::stdout().lock());
            trace(&mut stream, mode == "--trace-window")?;
            stream.flush()?;
        }
        Some(mode @ ("--probe" | "--reference")) => {
            let mut scratch = Scratch::default();
            for line in io::stdin().lock().lines() {
                if probe(&line?, &mut scratch, mode == "--reference").is_none() {
                    println!("{{\"status\":\"invalid\"}}");
                }
            }
        }
        Some("--grip-limit") => grip_limit(),
        Some("--benchmark") => benchmark(),
        Some(mode @ ("--batch-direct" | "--batch-window")) => {
            println!("{}", batch(mode == "--batch-window", 32))
        }
        None => summary(),
        _ => std::process::exit(2),
    }
    Ok(())
}
