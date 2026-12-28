//! G13 controls. Reconstruct each raw walk independently, including the two endpoint legs.
//! Timing uses two exact once-per-source methods. The deliberately simple oracle is untimed.
use super::*;
use crate::{fnv_mix_u64, paired_bench_hashed, FNV_OFFSET};
use std::hint::black_box;
use std::mem::size_of;

pub(super) type Rules = [[Rule; 16]; 16];

pub(super) fn oracle(g: &PortalGraph16, rules: &Rules, event: &Speech, ear: &Listener) -> Heard {
    // No cooked distance, reverse link, dominance, threshold table, cache, or witness helper.
    if !ear.eligible {
        return SILENT;
    }
    let mut best = SILENT;
    let mut rank = (true, u32::MAX, u32::MAX, u16::MAX);
    let mut consider = |edges: &[(usize, usize)]| {
        let mut distance = 0;
        let mut loss = 0;
        let mut route = 0;
        let mut cue_only = false;
        let mut exit = 255;
        let mut open = true;
        for (k, &(u, e)) in edges.iter().enumerate() {
            let r = rules[u][e];
            if r.blocked || (r.stop_after && k + 1 < edges.len()) {
                return;
            }
            open &= r.open;
            cue_only |= r.presence_only;
            distance += (u32::from(g.dist_dm[u][e]) * 4 + 9) / 10;
            loss += u32::from(g.loss_db_q1[u][e]);
            route = 16 * route + e as u16;
        }
        if let Some(&(u, e)) = edges.last() {
            let v = ear.room as usize;
            let mut ordinal = 0;
            for i in 0..=e {
                if g.to[u][i] == ear.room {
                    ordinal += 1;
                }
            }
            for j in 0..g.deg[v] {
                if g.to[v][j as usize] as usize == u {
                    ordinal -= 1;
                    if ordinal == 0 {
                        exit = j;
                        break;
                    }
                }
            }
            distance += u32::from(event.first_q2[edges[0].1]) + u32::from(ear.last_q2[exit as usize]);
        } else {
            distance = u32::from(ear.same_room_q2);
        }
        route += 4096 * edges.len() as u16;
        let (clear, audible) = match event.band {
            VocalBand::Whisper => (open && edges.len() <= 1 && distance <= 8 && loss <= 6, false),
            VocalBand::Normal => (distance <= 28 && loss <= 12, distance <= 28 && loss <= 24),
            VocalBand::Shout => (distance <= 100 && loss <= 20, distance <= 120 && loss <= 44),
        };
        let clear = clear && !cue_only;
        let candidate = (!clear, distance, loss, route);
        if (clear || audible) && candidate < rank {
            rank = candidate;
            best = Heard {
                outcome: WitnessOutcome {
                    signal: if clear { SignalLevel::Clear } else { SignalLevel::Muffled },
                    fact_secret_exposed: ear.permitted && clear,
                    directional_cue: true,
                },
                exit,
                route,
                dist_q2: distance as u8,
                loss_q1: loss as u8,
            };
        }
    };
    let s = event.room as usize;
    if event.room == ear.room {
        consider(&[]);
    }
    for i in 0..g.deg[s] as usize {
        let u = g.to[s][i] as usize;
        if u == ear.room as usize {
            consider(&[(s, i)]);
        }
        for j in 0..g.deg[u] as usize {
            let v = g.to[u][j] as usize;
            if v == ear.room as usize {
                consider(&[(s, i), (u, j)]);
            }
            for k in 0..g.deg[v] as usize {
                if g.to[v][k] == ear.room {
                    consider(&[(s, i), (u, j), (v, k)]);
                }
            }
        }
    }
    best
}

pub(super) fn junction() -> PortalGraph16 {
    let mut g = PortalGraph16::new();
    for (dm, q1) in [(80, 2), (50, 10), (30, 26)] {
        g.add_door(0, 1, dm, q1);
    }
    g
}

/// Mandatory check in the existing G13 kernel, in addition to the old room-pair sums.
pub fn check_hearing(grid: &PortalGraph16, fast: &Uniform, rev: Revision) -> bool {
    let cut = Cut { revision: rev, tick: 9, phase: Phase::S2 };
    let mut event = Speech { room: 0, band: VocalBand::Normal, first_q2: [2; 16], cut };
    let mut ear = Listener { room: 1, same_room_q2: 4, last_q2: [2; 16], eligible: true, permitted: true };
    let rules = [[Rule::OPEN; 16]; 16];
    let map = Snapshot::cook(grid, rev, |u, e| rules[u][e]).unwrap();
    let mut got = [SILENT];
    for band in [VocalBand::Whisper, VocalBand::Normal, VocalBand::Shout] {
        event.band = band;
        for s in 0..16 {
            event.room = s;
            for d in 0..16 {
                ear.room = d;
                let want = oracle(grid, &rules, &event, &ear);
                if map.hear(cut, &event, &[ear], &mut got, 4384).is_err()
                    || got[0] != want
                    || fast.signal(cut, &event, &ear) != Some(want.outcome)
                {
                    return false;
                }
            }
        }
    }
    let [open, closed, muffled] = warning();
    open.outcome.fact_secret_exposed
        && closed == SILENT
        && muffled.outcome.signal == SignalLevel::Muffled
        && !muffled.outcome.fact_secret_exposed
}

/// One warning, three independent cuts. Recompute after the middle aperture closes;
/// an alternate closing with a less attenuating short route allows only a presence cue.
fn warning() -> [Heard; 3] {
    let mut g = junction();
    let mut rules = [[Rule::OPEN; 16]; 16];
    [1, 2, 3].map(|rev| {
        let cut = Cut {
            revision: Revision { icell_id: 7, sound_portal_rev: rev, rollback_epoch: 2 },
            tick: 9,
            phase: if rev == 1 { Phase::S2 } else { Phase::S3 },
        };
        for room in 0..2 {
            rules[room][1].blocked = rev != 1;
            if rev == 3 {
                g.loss_db_q1[room][2] = 16;
            }
        }
        let event = Speech { cut, room: 0, band: VocalBand::Normal, first_q2: [2; 16] };
        let ear = Listener { room: 1, same_room_q2: 4, last_q2: [2; 16], eligible: true, permitted: true };
        let map = Snapshot::cook(&g, cut.revision, |u, e| rules[u][e]).unwrap();
        let mut got = [SILENT];
        map.hear(cut, &event, &[ear], &mut got, 4384).unwrap();
        assert_eq!(got[0], oracle(&g, &rules, &event, &ear));
        got[0]
    })
}

/// Private test evidence only. The listener's script never receives these route fields.
pub fn print_witness() {
    println!("{{");
    for (name, r) in ["open", "closed", "muffled"].into_iter().zip(warning()) {
        if name != "open" {
            println!(",");
        }
        let band = match r.outcome.signal {
            SignalLevel::Clear => "clear",
            SignalLevel::Muffled => "muffled",
            SignalLevel::Inaudible => "inaudible",
        };
        let value = |n: u16| if r == SILENT { "null".to_string() } else { n.to_string() };
        print!(
            r#""{name}":{{"band":"{band}","distance_q2":{},"loss_q1":{},"route":{}}}"#,
            value(r.dist_q2.into()),
            value(r.loss_q1.into()),
            value(r.route)
        );
    }
    println!("}}");
}

fn digest(rows: &[Heard]) -> u64 {
    rows.iter().fold(FNV_OFFSET, |h, r| {
        let bits = u64::from(r.route)
            | u64::from(r.dist_q2) << 16
            | u64::from(r.loss_q1) << 24
            | u64::from(r.exit) << 32
            | (r.outcome.signal as u64) << 40
            | (r.outcome.directional_cue as u64) << 48
            | (r.outcome.fact_secret_exposed as u64) << 49;
        fnv_mix_u64(h, bits)
    })
}

pub(super) fn fixture(name: &str) -> PortalGraph16 {
    let mut g = PortalGraph16::new();
    match name {
        "market" => {
            for i in 0..16 {
                if i % 4 < 3 {
                    g.add_door(i, i + 1, 12 + i as u16 % 8, i as u8 % 5);
                }
                if i < 12 {
                    g.add_door(i, i + 4, 15, 2);
                }
            }
            g.add_door(5, 6, 10, 13);
            g.add_door(5, 9, 24, 1);
        }
        "dense" => {
            for i in 0..16 {
                for j in 0..i {
                    g.add_door(i, j, 10 + (i * j % 10) as u16, (i ^ j) as u8 % 8);
                }
                if i % 2 == 1 {
                    g.add_door(i, i - 1, 11, 5);
                }
            }
        }
        "parallel" => {
            for _ in 0..16 {
                g.add_door(0, 1, 10, 2);
            }
        }
        "tradeoffs" | "long_leg" => {
            for i in 0..16 {
                g.add_door(0, 1, (16 - i) * 5, i as u8);
            }
        }
        _ => unreachable!(),
    }
    g
}

pub fn benchmark() {
    let rules = [[Rule::OPEN; 16]; 16];
    let cut = Cut { revision: Revision::default(), tick: 9, phase: Phase::S2 };
    println!(
        r#"{{"suite":"G13-hearing","rounds":21,"iterations":128,"snapshot_bytes":{},"field_bytes":{},"speaker_bytes":{},"ear_bytes":{},"result_bytes":{},"cases":["#,
        size_of::<Snapshot>(),
        size_of::<Field>(),
        size_of::<Speech>(),
        size_of::<Listener>(),
        size_of::<Heard>()
    );
    for (index, name) in ["market", "dense", "parallel", "tradeoffs", "long_leg"].into_iter().enumerate() {
        let g = fixture(name);
        let two_rooms = matches!(name, "parallel" | "tradeoffs" | "long_leg");
        let snapshot = Snapshot::cook(&g, cut.revision, |u, e| rules[u][e]).unwrap();
        let s = Speech {
            cut,
            room: if two_rooms { 0 } else { 5 },
            first_q2: std::array::from_fn(|i| if name == "long_leg" && i == 0 { 86 } else { (i % 7) as u8 }),
            band: if name == "market" { VocalBand::Normal } else { VocalBand::Shout },
        };
        let audience: [Listener; 64] = std::array::from_fn(|i| Listener {
            room: (i % if two_rooms { 2 } else { 16 }) as u8,
            last_q2: std::array::from_fn(|j| ((i + j * 3) % 11) as u8),
            same_room_q2: (i % 25) as u8,
            eligible: true,
            permitted: i % 4 != 0,
        });
        let (mut base, mut opt) = ([SILENT; 64], [SILENT; 64]);
        let base_work = snapshot.run::<false>(cut, &s, &audience, &mut base, 5392).unwrap();
        let opt_work = snapshot.hear(cut, &s, &audience, &mut opt, 5392).unwrap();
        for (i, ear) in audience.iter().enumerate() {
            assert_eq!(oracle(&g, &rules, &s, ear), base[i]);
            assert_eq!(base[i], opt[i]);
        }
        let mut measure = |cold: bool| {
            let rebuild = || {
                cold.then(|| {
                    let rules = black_box(&rules);
                    Snapshot::cook(black_box(&g), cut.revision, |u, e| rules[u][e]).unwrap()
                })
            };
            paired_bench_hashed(
                21,
                128,
                |hash| {
                    if hash {
                        digest(&base)
                    } else {
                        let fresh = rebuild();
                        let cell = fresh.as_ref().unwrap_or(&snapshot);
                        let work =
                            cell.run::<false>(cut, black_box(&s), black_box(&audience), &mut base, 5392).unwrap();
                        black_box(&base);
                        work as u64
                    }
                },
                |hash| {
                    if hash {
                        digest(&opt)
                    } else {
                        let fresh = rebuild();
                        let cell = fresh.as_ref().unwrap_or(&snapshot);
                        let work = cell.hear(cut, black_box(&s), black_box(&audience), &mut opt, 5392).unwrap();
                        black_box(&opt);
                        work as u64
                    }
                },
            )
        };
        let hot = measure(false);
        let cold = measure(true);
        assert_eq!(hot.base_digest, hot.v2_digest);
        assert_eq!(cold.base_digest, cold.v2_digest);
        assert_eq!(hot.v2_digest, cold.v2_digest);
        if index != 0 {
            println!(",");
        }
        print!(
            r#"{{"name":"{name}","listeners":64,"full_edges":{base_work},"pruned_edges":{opt_work},"full_us":{:.4},"pruned_us":{:.4},"rebuilt_full_us":{:.4},"rebuilt_pruned_us":{:.4},"digest":"0x{:016x}"}}"#,
            hot.base_us, hot.v2_us, cold.base_us, cold.v2_us, hot.v2_digest
        );
    }
    println!("]}}");
}
