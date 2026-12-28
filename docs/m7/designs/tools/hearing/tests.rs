use super::controls::{fixture, junction, oracle, Rules};
use super::*;
use crate::SplitMix64;

const REV: Revision = Revision { icell_id: 5, sound_portal_rev: 9, rollback_epoch: 2 };
const CUT: Cut = Cut { revision: REV, tick: 37, phase: Phase::S2 };
const NORMAL: Speech = Speech { cut: CUT, room: 0, band: VocalBand::Normal, first_q2: [0; 16] };
const EAR: Listener = Listener { room: 1, same_room_q2: 4, last_q2: [0; 16], eligible: true, permitted: true };
const OPEN_RULES: Rules = [[Rule::OPEN; 16]; 16];

fn resolve(g: &PortalGraph16, rules: &Rules, event: Speech, ear: Listener) -> Heard {
    let map = Snapshot::cook(g, event.cut.revision, |u, e| rules[u][e]).unwrap();
    let mut output = [SILENT];
    let mut full = [SILENT];
    let all = map.run::<false>(event.cut, &event, &[ear], &mut full, 4384).unwrap();
    let visited = map.hear(event.cut, &event, &[ear], &mut output, 4384).unwrap();
    assert!(visited <= all && all <= 4368);
    assert_eq!(output, full);
    assert_eq!(output[0], oracle(g, rules, &event, &ear));
    output[0]
}

#[test]
fn middle_door_carries_the_only_clear_warning_until_closing() {
    let g = junction();
    let pair = g.pareto_row(0).0[1];
    assert_eq!(crate::nav_tactical_ai::witness_by_either_label(NORMAL.band, pair, 0), SILENT.outcome);
    let mut rules = OPEN_RULES;
    let clear = resolve(&g, &rules, NORMAL, EAR);
    assert_eq!((clear.outcome.signal, clear.exit, clear.route), (SignalLevel::Clear, 1, 0x1001));
    assert!(clear.outcome.fact_secret_exposed);
    rules[0][1].blocked = true;
    let mut reply = NORMAL;
    reply.cut.phase = Phase::S3;
    reply.cut.revision.sound_portal_rev += 1;
    assert_eq!(resolve(&g, &rules, reply, EAR), SILENT);
    let mut g = g;
    g.loss_db_q1[0][2] = 16;
    let heard = resolve(&g, &rules, reply, EAR);
    assert_eq!(heard.outcome.signal, SignalLevel::Muffled);
    assert!(heard.outcome.directional_cue && !heard.outcome.fact_secret_exposed);
}

#[test]
fn nearest_exit_must_not_lend_its_offset_to_a_quieter_door() {
    let mut g = PortalGraph16::new();
    g.add_door(0, 1, 60, 2);
    g.add_door(0, 1, 30, 26);
    let pair = g.pareto_row(0).0[1];
    assert!(crate::nav_tactical_ai::witness_by_either_label(NORMAL.band, pair, 0).fact_secret_exposed);
    for first in 0..=8 {
        let (mut speech, mut ear) = (NORMAL, EAR);
        speech.first_q2[0] = first;
        ear.last_q2[0] = 8 - first;
        assert_eq!(resolve(&g, &OPEN_RULES, speech, ear), SILENT);
    }
    assert!(resolve(&g, &OPEN_RULES, NORMAL, EAR).outcome.fact_secret_exposed);
}

#[test]
fn whisper_requires_an_actual_open_direct_aperture() {
    let mut g = PortalGraph16::new();
    g.add_door(0, 2, 2, 0);
    g.add_door(2, 1, 2, 0);
    g.add_door(0, 1, 20, 6);
    let whisper = Speech { band: VocalBand::Whisper, ..NORMAL };
    let mut rules = OPEN_RULES;
    assert_eq!(resolve(&g, &rules, whisper, EAR).route, 0x1001);
    rules[0][1].open = false;
    assert_eq!(resolve(&g, &rules, whisper, EAR), SILENT);
    rules[0][1].open = true;
    for loss in [7, 12, 13] {
        g.loss_db_q1[0][1] = loss;
        assert_eq!(resolve(&g, &rules, whisper, EAR), SILENT);
    }
}

#[test]
fn charge_the_source_leg_before_comparing_prefixes() {
    let mut g = PortalGraph16::new();
    g.add_door(0, 2, 1, 0);
    g.add_door(0, 2, 8, 8);
    g.add_door(2, 3, 5, 1);
    g.add_door(3, 1, 8, 1);
    let mut speech = NORMAL;
    speech.first_q2[0] = 23;
    let yes = resolve(&g, &OPEN_RULES, speech, EAR);
    assert_eq!((yes.route, yes.dist_q2, yes.loss_q1), (0x3121, 10, 10));
    let mut rules = OPEN_RULES;
    rules[0][1].stop_after = true;
    assert_eq!(resolve(&g, &rules, speech, EAR), SILENT);
    rules[0][0].stop_after = true;
    rules[0][1].stop_after = false;
    assert_eq!(resolve(&g, &rules, NORMAL, EAR), yes);

    // An expensive first leg can make leaving and returning the only viable route.
    let mut loopback = PortalGraph16::new();
    loopback.add_door(0, 2, 1, 0);
    loopback.add_door(0, 1, 1, 0);
    let mut event = NORMAL;
    event.first_q2[1] = 28;
    assert_eq!(resolve(&loopback, &OPEN_RULES, event, EAR).route, 0x3001);
}

#[test]
fn terminal_and_continuation_class_are_distinct() {
    let mut g = PortalGraph16::new();
    g.add_door(0, 2, 1, 0);
    g.add_door(0, 2, 5, 3);
    g.add_door(2, 1, 1, 1);
    let mut rules = OPEN_RULES;
    rules[0][0].presence_only = true;
    assert_eq!(resolve(&g, &rules, NORMAL, EAR).route, 0x2012);
    rules[0][1].stop_after = true;
    assert_eq!(resolve(&g, &rules, NORMAL, EAR).outcome.signal, SignalLevel::Muffled);
    assert_eq!(resolve(&g, &rules, NORMAL, Listener { room: 2, ..EAR }).outcome.signal, SignalLevel::Clear);
    rules[0][0].blocked = true;
    assert_eq!(resolve(&g, &rules, NORMAL, EAR), SILENT);
}

#[test]
fn range_loss_and_sentinel_boundaries() {
    for (band, clear_d, clear_l, max_d, max_l) in
        [(VocalBand::Whisper, 8, 6, 8, 6), (VocalBand::Normal, 28, 12, 28, 24), (VocalBand::Shout, 100, 20, 120, 44)]
    {
        let speech = Speech { band, ..NORMAL };
        for d in [clear_d - 1, clear_d, clear_d + 1, max_d, max_d + 1, 254, 255] {
            for loss in [clear_l, clear_l + 1, max_l, max_l + 1, 254, 255] {
                let mut g = PortalGraph16::new();
                g.add_door(0, 1, 1, loss);
                let ear = Listener { last_q2: [d - 1; 16], ..EAR };
                let got = resolve(&g, &OPEN_RULES, speech, ear);
                let want = if d <= clear_d && loss <= clear_l {
                    SignalLevel::Clear
                } else if d <= max_d && loss <= max_l {
                    SignalLevel::Muffled
                } else {
                    SignalLevel::Inaudible
                };
                assert_eq!(got.outcome.signal, want);
            }
        }
    }
    let mut g = PortalGraph16::new();
    g.add_door(0, 1, u16::MAX, 0);
    assert_eq!(resolve(&g, &OPEN_RULES, NORMAL, EAR), SILENT);
}

#[test]
fn same_room_authorization_and_frozen_listeners() {
    let g = PortalGraph16::new();
    let mut ear = Listener { room: 0, permitted: false, ..EAR };
    let heard = resolve(&g, &OPEN_RULES, NORMAL, ear);
    assert_eq!((heard.route, heard.outcome.signal), (0, SignalLevel::Clear));
    assert!(!heard.outcome.fact_secret_exposed);
    ear.permitted = true;
    assert!(resolve(&g, &OPEN_RULES, NORMAL, ear).outcome.fact_secret_exposed);
    ear.eligible = false;
    assert_eq!(resolve(&g, &OPEN_RULES, NORMAL, ear), SILENT);
}

#[test]
fn uniform_signal_cache_guards_both_legs_and_door_class() {
    let g = fixture("parallel");
    let mut table = PortalAcousticCacheV2::zeroed();
    let fast = Uniform::build(&g, REV, |_, _| Rule::OPEN, &mut table).unwrap();
    assert!(fast.signal(CUT, &NORMAL, &EAR).unwrap().fact_secret_exposed);
    let (mut speech, mut ear) = (NORMAL, EAR);
    speech.first_q2[0] = 1;
    ear.last_q2[0] = 1;
    assert_eq!(fast.signal(CUT, &speech, &EAR), None);
    assert_eq!(fast.signal(CUT, &NORMAL, &ear), None);
    assert!(Uniform::build(&g, REV, |_, _| Rule { open: false, ..Rule::OPEN }, &mut PortalAcousticCacheV2::zeroed())
        .is_none());
    assert!(Uniform::build(&junction(), REV, |_, _| Rule::OPEN, &mut PortalAcousticCacheV2::zeroed()).is_none());
    assert!(!fast.table().max_hearing_passes(16, 1, 0, 255, 255));
    assert!(!fast.table().max_hearing_passes(0, 17, 0, 255, 255));
}

#[test]
fn stale_cut_and_bad_rooms_clear_all_output_before_return() {
    let g = fixture("parallel");
    let map = Snapshot::cook(&g, REV, |_, _| Rule::OPEN).unwrap();
    let mut table = PortalAcousticCacheV2::zeroed();
    let fast = Uniform::build(&g, REV, |_, _| Rule::OPEN, &mut table).unwrap();
    let prior = resolve(&g, &OPEN_RULES, NORMAL, EAR);
    for i in 0..6 {
        let mut cut = CUT;
        match i {
            0 => cut.tick += 1,
            1 => cut.phase = Phase::S3,
            2 => cut.revision.icell_id += 1,
            3 => cut.revision.sound_portal_rev += 1,
            4 => cut.revision.rollback_epoch += 1,
            _ => cut.phase = Phase::S0,
        }
        let mut out = [prior; 2];
        let event = if (2..=4).contains(&i) { Speech { cut, ..NORMAL } } else { NORMAL };
        assert_eq!(map.hear(cut, &event, &[EAR; 2], &mut out, 5000), Err(Refused::WrongCut));
        assert_eq!(out, [SILENT; 2]);
        assert_eq!(fast.signal(cut, &event, &EAR), None);
    }
    let mut out = [prior; 2];
    assert_eq!(map.hear(CUT, &NORMAL, &[EAR, Listener { room: 16, ..EAR }], &mut out, 5000), Err(Refused::OutsideCell));
    assert_eq!(out, [SILENT; 2]);
    assert_eq!(map.hear(CUT, &Speech { room: 16, ..NORMAL }, &[EAR; 2], &mut out, 5000), Err(Refused::OutsideCell));
}

#[test]
fn maximum_work_admission_and_malformed_reverse_links() {
    let mut g = fixture("parallel");
    let map = Snapshot::cook(&g, REV, |_, _| Rule::OPEN).unwrap();
    let mut out = [SILENT; 256];
    let ears = [EAR; 256];
    assert_eq!(map.hear(CUT, &NORMAL, &[], &mut [], 0), Ok(0));
    assert_eq!(map.hear(CUT, &NORMAL, &ears, &mut out, 8464), Ok(32));
    assert!(out.iter().all(|h| h.outcome.fact_secret_exposed && h.route == 0x1000));
    assert_eq!(map.hear(CUT, &NORMAL, &ears, &mut out, 8463), Err(Refused::Work));
    assert_eq!(out, [SILENT; 256]);
    assert_eq!(map.hear(CUT, &NORMAL, &[EAR; 257], &mut [SILENT; 257], u16::MAX), Err(Refused::Capacity));
    assert_eq!(map.hear(CUT, &NORMAL, &[EAR; 2], &mut out, u16::MAX), Err(Refused::Capacity));
    g.deg[0] = 15;
    assert!(matches!(Snapshot::cook(&g, REV, |_, _| Rule::OPEN), Err(Refused::BadTopology)));
    g.deg[0] = 17;
    assert!(matches!(Snapshot::cook(&g, REV, |_, _| Rule::OPEN), Err(Refused::BadTopology)));
    g.deg[0] = 16;
    g.to[0][0] = 16;
    assert!(matches!(Snapshot::cook(&g, REV, |_, _| Rule::OPEN), Err(Refused::BadTopology)));
}

#[test]
fn tradeoffs_and_dense_graphs_agree_at_every_exit() {
    for name in ["market", "dense", "parallel", "tradeoffs"] {
        let g = fixture(name);
        let map = Snapshot::cook(&g, REV, |_, _| Rule::OPEN).unwrap();
        for band in [VocalBand::Whisper, VocalBand::Normal, VocalBand::Shout] {
            let speech = Speech { band, ..NORMAL };
            for d in 0..16 {
                for j in 0..g.deg[d] as usize {
                    let mut ear = Listener { room: d as u8, last_q2: [255; 16], same_room_q2: 255, ..EAR };
                    ear.last_q2[j] = 0;
                    let mut out = [SILENT];
                    map.hear(CUT, &speech, &[ear], &mut out, 4384).unwrap();
                    assert_eq!(out[0], oracle(&g, &OPEN_RULES, &speech, &ear), "{name} {d} {j}");
                }
            }
        }
    }
}

#[test]
fn randomized_directed_rules_match_raw_walks_and_listener_permutations() {
    let mut rng = SplitMix64::new(0x41555354454e);
    for case in 0..64 {
        let mut g = PortalGraph16::new();
        let mut rules = OPEN_RULES;
        for _ in 0..60 {
            let (a, b) = ((rng.next_u32() % 16) as usize, (rng.next_u32() % 16) as usize);
            if a == b || g.deg[a] == 16 || g.deg[b] == 16 {
                continue;
            }
            let bound = [4, 16, 40, 768][case % 4];
            g.add_door(a, b, (rng.next_u32() % bound) as u16, (rng.next_u32() % 16) as u8);
        }
        for row in &mut rules {
            for r in row {
                let mask = rng.next_u32();
                *r = Rule {
                    blocked: mask & 7 == 0,
                    open: mask & 8 == 0,
                    presence_only: mask & 48 == 0,
                    stop_after: mask & 192 == 0,
                };
            }
        }
        let map = Snapshot::cook(&g, REV, |u, i| rules[u][i]).unwrap();
        for band in [VocalBand::Whisper, VocalBand::Normal, VocalBand::Shout] {
            for src in 0..16 {
                let speech = Speech {
                    room: src,
                    band,
                    first_q2: std::array::from_fn(|_| (rng.next_u32() % 10) as u8),
                    ..NORMAL
                };
                let mut ears: [Listener; 16] = std::array::from_fn(|j| Listener {
                    room: j as u8,
                    last_q2: std::array::from_fn(|_| (rng.next_u32() % 12) as u8),
                    same_room_q2: (rng.next_u32() % 128) as u8,
                    eligible: rng.next_u32() % 16 != 0,
                    permitted: rng.next_u32() % 4 != 0,
                });
                let mut out = [SILENT; 16];
                let mut baseline = [SILENT; 16];
                map.hear(CUT, &speech, &ears, &mut out, 4624).unwrap();
                map.run::<false>(CUT, &speech, &ears, &mut baseline, 4624).unwrap();
                assert_eq!(baseline, out);
                assert_eq!(out, ears.map(|ear| oracle(&g, &rules, &speech, &ear)), "case {case} {src} {band:?}");
                ears.reverse();
                baseline.reverse();
                map.hear(CUT, &speech, &ears, &mut out, 4624).unwrap();
                assert_eq!(baseline, out);
            }
        }
    }
}
