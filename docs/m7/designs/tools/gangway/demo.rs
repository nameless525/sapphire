use crate::motion::{finish, LENGTH, SCALE};
use crate::plan::{Cell, Offer, Rider, Tick, CELLS, EMPTY, HORIZON, K, N};
use crate::sweep::{self, Event};

pub fn rider(ticket: u64, release: Tick, deadline: Tick, lag: Tick) -> Rider {
    Rider {
        id: ticket.rotate_left(32),
        ticket,
        release,
        deadline,
        lag,
    }
}

pub fn four() -> [[Rider; 2]; 2] {
    [
        [rider(1, 300, 1320, 12), rider(3, 480, 1860, 12)],
        [rider(2, 180, 1020, 12), rider(4, 180, 1800, 12)],
    ]
}

pub fn full() -> [[Rider; N]; 2] {
    std::array::from_fn(|side| {
        std::array::from_fn(|rank| {
            let i = 2 * rank + side;
            rider(
                (1u64 << 32) - N as u64 + i as u64,
                (i % 4) as Tick * 15,
                (3300 + 240 * rank as Tick).min(HORIZON - finish(N, rank)),
                8 + (7 * i % 11) as Tick,
            )
        })
    })
}

pub fn control() {
    let mut work = vec![EMPTY; CELLS];
    crate::envelope::verify();
    let [a, b] = four();
    for duration in [528, 529] {
        let plan = Offer {
            lines: [&a, &b],
            holds: 1,
            duration,
        }
        .compile(&mut work)
        .unwrap();
        if duration == 529 {
            assert!(plan.start().is_none());
            continue;
        }
        for (t, want) in [
            (264, [(2, 180), (1, 1212), (3, 1296), (4, 1800)]),
            (265, [(2, 180), (4, 264), (1, 1296), (3, 1380)]),
        ] {
            let log = sweep::run(&plan, &[(t, 528)]).unwrap();
            assert_eq!(sweep::check(&plan, &log).unwrap().holds, 1);
            let actual: Vec<_> = log
                .iter()
                .filter_map(|e| match e {
                    Event::Start(l) => Some((l.ticket, l.start)),
                    _ => None,
                })
                .collect();
            assert_eq!(actual, want);
        }
    }

    let [a, b] = full();
    let plan = Offer {
        lines: [&a, &b],
        holds: K,
        duration: 528,
    }
    .compile(&mut work)
    .unwrap();
    let log = sweep::run(&plan, &[(84, 528), (5040, 528)]).unwrap();
    let mut compact = crate::strips::Work::new();
    let short = compact.open(plan.offer()).unwrap().unwrap();
    assert_eq!(sweep::drive(short, &[(84, 528), (5040, 528)]).unwrap(), log);
    let audit = sweep::check(&plan, &log).unwrap();
    let gate = sweep::replay(&plan, &log).unwrap();
    assert_eq!((audit.launches, audit.holds), (2 * N, K));
    assert!(audit.turns > 1 && audit.spans > 10_000 && audit.rest <= HORIZON);
    for j in 0..N {
        let x = (N - j) as i64 * SCALE;
        assert_eq!(
            gate.position(0, j, audit.rest),
            Some((i64::from(LENGTH) * SCALE + x, 3 * SCALE / 4))
        );
        assert_eq!(gate.position(1, j, audit.rest), Some((-x, -3 * SCALE / 4)));
    }
    println!(
        "D14 gangway passed {} residents, {} interruptions, {} states, {} bytes",
        audit.launches,
        audit.holds,
        plan.cell_count(),
        plan.cell_count() * std::mem::size_of::<Cell>()
    );
}
