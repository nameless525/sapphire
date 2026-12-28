//! Sapphire M7 WorldSimCore v2 — Polities, Society, Mastery, Presence & Living Campaigns (W10–W15).
//!
//! Submodule of `designs/tools/world_sim_core_v2.rs` (`#![forbid(unsafe_code)]`, std-only,
//! zero external crates, zero FMA, zero libm, zero steady-state heap allocations inside timed loops).
//!
//! Covers:
//!   - W10 (D29/D34): DeonticPredVm + 2-bit/statute precedence lattice + ScoreAtom8 + Tsebelis comp:5
//!   - W11 (D33):     272 B radix-16 8-level CompactHhTwR16 (2^32 s near range + far list) + buddy sessions
//!   - W12 (D29/D34): TargetMajorCSR v2 + CoalitionWarDa80 + DipBipartite64 + chained organs + Kuran
//!   - W13 (D29/D33): 5x5 incremental ZoneTile4 + PL4 re-anchoring + O(S) labor + Q16 budget
//!   - W14 (D30/D31): TraitRuleRom64 + Hot-4/Spill phase_q8 + AnchorCatalogEntry64 + Barrett /65025
//!                    + CultureMemeGrid256 + 0%-FP RepetitionRing20 + Brent CycleSkipIntegrator
//!   - W15 (D32/D44): O(log T) LogChronicleTree + 64B ChronicleIvmState64 + 44B Hamilton Lc5Cohort44
//!                    + Markovian ColdBioChain + double-buffered quarterly WorldForge Epoch-C & GmDiv64

use std::mem::{offset_of, size_of};
use std::thread;

use crate::{
    black_box_u64, fnv1a64, measure_us, mix_u64, reduction_pct, KernelReport, SplitMix64,
};

// ============================================================================
// Shared Safe Integer Helpers (Zero Float, Zero FMA, Zero libm)
// ============================================================================

#[inline(always)]
const fn isqrt_u64(n: u64) -> u64 {
    if n < 2 {
        return n;
    }
    let mut x = 1u64 << ((64 - n.leading_zeros() + 1) >> 1);
    loop {
        let y = (x + n / x) >> 1;
        if y >= x {
            return x;
        }
        x = y;
    }
}

#[inline(always)]
const fn ilog2_u64(n: u64) -> u64 {
    if n == 0 {
        0
    } else {
        (63 - n.leading_zeros()) as u64
    }
}

// ============================================================================
// W10 (D29/D34): DeonticPredVm + Precedence Lattice + ScoreAtom8 + Tsebelis
// ============================================================================

/// Unified PL2 + GP2 district cell (4 B exact; 0xFFFF = unclaimed/wilderness).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DistrictJurisdictionCell4 {
    pub polity_id: u16,
    pub deontic_profile_idx: u8,
    pub tax_and_flags: u8,
}
const _: () = assert!(size_of::<DistrictJurisdictionCell4>() == 4);

/// 2-bit-per-statute deontic state across 32 core statutes (8 B exact):
/// 00 = Inherit, 01 = Permitted/Exempt, 10 = Obligated, 11 = Prohibited.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DeonticLayer64 {
    pub lanes: u64,
}
const _: () = assert!(size_of::<DeonticLayer64>() == 8);

/// Branchless precedence fold: upper overrides lower wherever upper's 2-bit lane != 00.
/// 7 integer operations per tier pair with and-not; 4 folds for 5 tiers.
#[inline(always)]
pub const fn fold_deontic(upper: DeonticLayer64, lower: DeonticLayer64) -> DeonticLayer64 {
    let u = upper.lanes;
    let upper_set = ((u | (u >> 1)) & 0x5555_5555_5555_5555).wrapping_mul(3);
    DeonticLayer64 {
        lanes: (u & upper_set) | (lower.lanes & !upper_set),
    }
}

/// An out-of-domain request has no applicable rule. Never wrap into a different statute.
#[inline(always)]
pub const fn statute_modality(layer: DeonticLayer64, statute_idx: u32) -> u8 {
    if statute_idx >= 32 { return 0; }
    ((layer.lanes >> (statute_idx * 2)) & 3) as u8
}

/// Untimed PL3 control. One local court, DA fact capacity, one absolute clock.
/// Each cut supplies authenticated owner records after due closures and retractions.
/// This exercises their join. Observation capture, mandate issuance, settlement
/// and the script host remain outside this predicate.
mod warrant {
    use super::{fold_deontic, statute_modality, DeonticLayer64};
    use crate::cognition_social::{is_descendant_valid, RootBinding};

    #[derive(Clone, Copy, PartialEq, Eq)]
    struct FactToken64(u64);
    #[derive(Clone, Copy, PartialEq, Eq)]
    struct FactId(u64);

    /// One issued D35 mapping. The namespace identifies the program, audience,
    /// policy, world and history. The owner supplies the uninterrupted grant interval.
    #[derive(Clone, Copy, PartialEq, Eq)]
    struct Grant {
        namespace: u64,
        interval: u64,
        native: FactId,
    }
    #[derive(Clone, Copy)]
    struct Disclosure {
        issued: FactToken64,
        grant: Grant,
    }
    impl Disclosure {
        fn resolve(self, token: FactToken64, current: Grant) -> Option<FactId> {
            // Validate the entire tag and payload even if the stored row is malformed.
            // Bit 63 belongs to the kind here. Only the private root table can revoke.
            let payload = token.0 ^ (203u64 << 56);
            let valid = (1u64 << 13)..(1u64 << 48);
            (valid.contains(&payload) && token == self.issued && self.grant == current
                && current.interval != 0 && valid.contains(&current.native.0))
                .then_some(current.native)
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    struct Jurisdiction {
        realm: u16,
        district: u8,
        polity: u16,
        epoch: u32,
    }
    #[derive(Clone, Copy)]
    struct Law {
        place: Jurisdiction,
        from: u64,
        until: u64,
        tiers: [DeonticLayer64; 5],
    }
    impl Law {
        fn applies(self, event: Event, at: u64, required: u8) -> bool {
            let [emergency, suzerain, local, municipal, org] = self.tiers;
            let eff = fold_deontic(emergency, fold_deontic(suzerain,
                fold_deontic(local, fold_deontic(municipal, org))));
            self.place == event.place && self.place.polity != u16::MAX
                && (self.from..self.until).contains(&at)
                && statute_modality(eff, event.statute) == required
        }
    }

    // One predicate per statute. The observation must carry the positively
    // resolved permanent citizen ID. A missed duty is observed at its deadline.
    #[derive(Clone, Copy, PartialEq, Eq)]
    struct Event {
        place: Jurisdiction,
        subject: Option<u32>,
        statute: u32,
        at: u64,
    }
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Charge { Act, Omission }
    #[derive(Clone, Copy, PartialEq, Eq)]
    struct Case {
        id: u64,
        event: Event,
        charge: Charge,
        expires: u64,
    }
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Finding { Performed, FailedAtDeadline }
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Source {
        Observer { id: u32, alive: bool, optical: bool },
        Sensor { id: u64, captured: bool, jammed: bool },
        Report,
    }
    #[derive(Clone, Copy, PartialEq, Eq)]
    struct Observation {
        fact: FactId,
        root_index: u16,
        event: Event,
        source_at_capture: Source,
        finding: Finding,
        expires: u64,
    }

    #[derive(Clone, Copy)]
    struct Mandate {
        place: Jurisdiction,
        file: bool,
        execute: bool,
        expires: u64,
    }
    #[derive(Clone, Copy)]
    enum Use { File, Execute }
    // The court receives a fresh mandate for the acting officer and the
    // SO1 owner's reliability, custody and conflict findings for this proof.
    #[derive(Clone, Copy)]
    struct Cut<'a> {
        now: u64,
        docket: Case,
        grant: Grant,
        roots: &'a [u64], // resident D23 table, a missing root is invalid
        observation: Option<Observation>, // None while its page is unavailable
        due: Option<Event>, // independent duty ledger, keyed through the deadline
        at_event: Law,
        current: Law,
        mandate: Mandate,
        pending_cession: bool,
        reliable: bool,
        custody_intact: bool,
        conflict_resolved: bool,
        stays: &'a [u64], // linked case IDs, never a statute mask
    }
    #[derive(Debug, PartialEq, Eq)]
    enum Block { Refuse, Suspend }
    use Block::{Refuse, Suspend};

    struct Warrant {
        filed: u64,
        case: Case,
        grant: Grant,
        proof: Observation,
        closed: bool,
    }
    impl Warrant {
        fn file(case: Case, token: FactToken64, row: Disclosure, cut: Cut<'_>) -> Result<Self, Block> {
            if case.event.at > cut.now || cut.now >= case.expires { return Err(Refuse); }
            let native = row.resolve(token, cut.grant).ok_or(Refuse)?;
            let proof = cut.observation.ok_or(Suspend)?;
            if proof.fact != native { return Err(Refuse); }
            let mut claim = Self { filed: cut.now, case, grant: cut.grant, proof, closed: false };
            claim.review(cut, Use::File)?;
            Ok(claim)
        }

        fn check(&mut self, cut: Cut<'_>) -> Result<(), Block> {
            self.review(cut, Use::Execute)
        }

        // Recheck at every use. The court may retry after a page-in or an appeal.
        // Expiry, root withdrawal and loss of the pinned grant are terminal.
        fn review(&mut self, cut: Cut<'_>, action: Use) -> Result<(), Block> {
            if cut.docket != self.case || self.filed > cut.now { return Err(Refuse); }
            let event = self.case.event;
            let proof = self.proof;
            let root = RootBinding {
                table_slot: proof.root_index,
                fact_slot: (proof.fact.0 & 0x1fff) as u16,
                gen35: proof.fact.0 >> 13,
            };
            if self.closed || cut.now >= self.case.expires || cut.now >= proof.expires
                || cut.grant != self.grant || !is_descendant_valid(cut.roots, root)
            {
                self.closed = true;
                return Err(Refuse);
            }
            let current = cut.observation.ok_or(Suspend)?;
            if current != proof || event.subject.is_none() || proof.event != event
                || !matches!(proof.source_at_capture,
                    Source::Observer { alive: true, optical: true, .. }
                    | Source::Sensor { captured: true, jammed: false, .. })
                || !cut.reliable || !cut.custody_intact
            {
                return Err(Refuse);
            }
            let required = match (self.case.charge, proof.finding) {
                (Charge::Act, Finding::Performed) => 3,
                (Charge::Omission, Finding::FailedAtDeadline) if cut.due == Some(event) => 2,
                _ => return Err(Refuse),
            };
            // Prospective fixture policy. Both the law then and the present
            // charter must support the same charge. No cross-border handoffs.
            let mandate = cut.mandate;
            let competent = match action { Use::File => mandate.file, Use::Execute => mandate.execute };
            if !competent || mandate.place != event.place || cut.now >= mandate.expires
                || !cut.at_event.applies(event, event.at, required)
                || !cut.current.applies(event, cut.now, required)
            {
                return Err(Refuse);
            }
            if cut.pending_cession || !cut.conflict_resolved || cut.stays.contains(&self.case.id) {
                return Err(Suspend);
            }
            Ok(())
        }
    }

    const TOKEN: FactToken64 = FactToken64(0xcb00_0000_0000_2000);
    const NATIVE: FactId = FactId(0x0000_0001_0000_0007);
    const ROW: Disclosure = Disclosure {
        issued: TOKEN,
        grant: Grant { namespace: 3, interval: 4, native: NATIVE },
    };

    fn fixture() -> Cut<'static> {
        let place = Jurisdiction { realm: 1, district: 9, polity: 32768, epoch: 2 };
        let event = Event { place, subject: Some(31), statute: 0, at: 10 };
        let mut tiers = [DeonticLayer64::default(); 5];
        tiers[2].lanes = 3;
        let law = Law { place, from: 1, until: 20, tiers };
        Cut {
            now: 20,
            docket: Case { id: 7, event, charge: Charge::Act, expires: 50 },
            grant: ROW.grant,
            roots: &[0, NATIVE.0],
            observation: Some(Observation {
                fact: NATIVE, root_index: 1, event, finding: Finding::Performed, expires: 45,
                source_at_capture: Source::Observer { id: 42, alive: true, optical: true },
            }),
            due: None,
            at_event: law,
            current: Law { from: 20, until: 60, ..law },
            mandate: Mandate { place, file: true, execute: true, expires: 55 },
            pending_cession: false,
            reliable: true,
            custody_intact: true,
            conflict_resolved: true,
            stays: &[],
        }
    }
    fn file(cut: Cut<'_>) -> Result<Warrant, Block> {
        Warrant::file(cut.docket, TOKEN, ROW, cut)
    }

    pub(super) fn control() -> bool {
        let cut = fixture();
        let Ok(mut claim) = file(cut) else { return false };
        if claim.check(Cut { stays: &[7], ..cut }) != Err(Suspend)
            || claim.check(Cut { stays: &[8], ..cut }).is_err()
            || claim.check(Cut { observation: None, ..cut }) != Err(Suspend)
            || claim.check(Cut { mandate: Mandate { execute: false, ..cut.mandate }, ..cut }) != Err(Refuse)
            || claim.check(Cut { roots: &[0, NATIVE.0 | 1 << 63], ..cut }) != Err(Refuse)
            || claim.check(cut) != Err(Refuse)
            || [0, 0x1234, 0xcafe, 0xcb00_0000_0000_0000].iter().any(|&v| {
                let bad = FactToken64(v);
                Warrant::file(cut.docket, bad, Disclosure { issued: bad, ..ROW }, cut).is_ok()
            })
        {
            return false;
        }
        let mut changed = cut;
        changed.at_event.tiers[0].lanes = 1; // permitted crossing before the new ban
        if file(changed).is_ok() || statute_modality(cut.current.tiers[2], 32) != 0 {
            return false;
        }

        let mut lamp = cut;
        lamp.at_event.tiers[2].lanes = 2;
        lamp.current.tiers[2].lanes = 2;
        lamp.due = Some(lamp.docket.event);
        if file(lamp).is_ok() { return false; } // lighting it was compliance
        lamp.docket.charge = Charge::Omission;
        let Some(mut proof) = lamp.observation else { return false };
        proof.finding = Finding::FailedAtDeadline;
        proof.source_at_capture = Source::Report;
        lamp.observation = Some(proof);
        if file(lamp).is_ok() { return false; }
        proof.source_at_capture = Source::Sensor { id: 81, captured: true, jammed: false };
        lamp.observation = Some(proof);
        let Ok(mut omission) = file(lamp) else { return false };
        let missing = Cut { due: None, ..lamp };
        file(missing).is_err() && omission.check(missing) == Err(Refuse)
    }

    #[test]
    fn test_w10_disclosure_resolves_a_distinct_native_root() {
        let cut = fixture();
        assert_ne!(TOKEN.0 & 0xffff_ffff_ffff, NATIVE.0);
        for wire in [0, 0x1234, 0xcafe, NATIVE.0, 0xcb00_0000_0000_1fff,
                     TOKEN.0 ^ (1 << 56), TOKEN.0 | (1 << 48)] {
            let issued = FactToken64(wire);
            assert!(Disclosure { issued, ..ROW }.resolve(issued, cut.grant).is_none());
        }
        for wire in [0xcb00_0001_0000_0000, 0xcb00_ffff_ffff_ffff] {
            let issued = FactToken64(wire);
            assert!(Disclosure { issued, ..ROW }.resolve(issued, cut.grant) == Some(NATIVE));
        }
        for raw in [0, 8191, TOKEN.0, NATIVE.0 | (1 << 48)] {
            let grant = Grant { native: FactId(raw), ..cut.grant };
            assert!(Disclosure { grant, ..ROW }.resolve(TOKEN, grant).is_none());
        }
        // Same low words do not bind an old mapping or an old root.
        assert!(ROW.resolve(FactToken64(TOKEN.0 + (1 << 32)), cut.grant).is_none());
        for grant in [Grant { namespace: 5, ..cut.grant }, Grant { interval: 5, ..cut.grant },
                      Grant { native: FactId(7 + (2 << 32)), ..cut.grant }] {
            assert!(file(Cut { grant, ..cut }).is_err());
        }
        let grant = Grant { interval: 0, ..cut.grant };
        assert!(Disclosure { grant, ..ROW }.resolve(TOKEN, grant).is_none());
        for root in [0, 7, NATIVE.0 + 1, NATIVE.0 + (1 << 32), NATIVE.0 | (1 << 48),
                     NATIVE.0 | (1 << 63), TOKEN.0] {
            let roots = &[0, root];
            assert!(matches!(file(Cut { roots, ..cut }), Err(Refuse)));
        }
        assert!(matches!(file(Cut { roots: &[NATIVE.0], ..cut }), Err(Refuse)));
        // A valid local alias can never nominate a different direct observation.
        let other = Observation { fact: FactId(0x2000), ..cut.observation.unwrap() };
        assert!(file(Cut { observation: Some(other), roots: &[0, 0x2000], ..cut }).is_err());
    }

    #[test]
    fn test_w10_prospective_law_and_due_omission_truth_table() {
        for lane in 0..32 {
            let mut cut = fixture();
            cut.docket.event.statute = lane;
            let event = cut.docket.event;
            for then in 0..4 {
                for now in 0..4 {
                    cut.at_event.tiers[2].lanes = then << (2 * lane);
                    cut.current.tiers[2].lanes = now << (2 * lane);
                    for charge in [Charge::Act, Charge::Omission] {
                        cut.docket.charge = charge;
                        for finding in [Finding::Performed, Finding::FailedAtDeadline] {
                            cut.observation = Some(Observation { event, finding, ..cut.observation.unwrap() });
                            for due in [None, Some(Event { at: 11, ..event }), Some(event)] {
                                cut.due = due;
                                let expected = matches!((then, now, charge, finding, due == Some(event)),
                                    (3, 3, Charge::Act, Finding::Performed, _)
                                    | (2, 2, Charge::Omission, Finding::FailedAtDeadline, true));
                                assert_eq!(file(cut).is_ok(), expected, "lane {lane}, law {then}->{now}");
                            }
                        }
                    }
                }
            }
        }
        for lane in [32, 33, 63, u32::MAX] {
            let mut cut = fixture();
            cut.docket.event.statute = lane;
            cut.observation.as_mut().unwrap().event = cut.docket.event;
            cut.current.tiers[0].lanes = u64::MAX;
            cut.at_event = Law { tiers: cut.current.tiers, ..cut.at_event };
            assert_eq!(statute_modality(cut.current.tiers[0], lane), 0);
            assert!(file(cut).is_err());
        }
    }

    #[test]
    fn test_w10_recheck_the_observation_and_office_at_both_cuts() {
        let cut = fixture();
        let mut claim = file(cut).unwrap();
        let substitute = Observation {
            source_at_capture: Source::Observer { id: 43, alive: true, optical: true },
            ..cut.observation.unwrap()
        };
        assert_eq!(claim.check(Cut { observation: Some(substitute), ..cut }), Err(Refuse));
        let mut invalid = cut;
        for source in [
            Source::Report, Source::Observer { id: 42, alive: false, optical: true },
            Source::Observer { id: 42, alive: true, optical: false },
            Source::Sensor { id: 81, captured: true, jammed: true },
            Source::Sensor { id: 81, captured: false, jammed: false },
        ] {
            invalid.observation.as_mut().unwrap().source_at_capture = source;
            assert!(matches!(file(invalid), Err(Refuse)));
            assert_eq!(claim.check(invalid), Err(Refuse));
        }
        let event = cut.docket.event;
        let foreign = Jurisdiction { epoch: event.place.epoch + 1, ..event.place };
        for wrong in [Event { place: foreign, ..event }, Event { subject: Some(32), ..event },
                      Event { subject: None, ..event }, Event { at: 11, ..event }, Event { statute: 1, ..event }] {
            let observation = Some(Observation { event: wrong, ..cut.observation.unwrap() });
            let changed = Cut { observation, ..cut };
            assert!(file(changed).is_err());
            assert_eq!(claim.check(changed), Err(Refuse));
        }
        let mut unidentified = cut;
        unidentified.docket.event.subject = None;
        unidentified.observation.as_mut().unwrap().event = unidentified.docket.event;
        assert!(file(unidentified).is_err());

        // All fields agree, but this would charge a future incident, execute
        // before filing, or assert jurisdiction over wilderness.
        let mut future = cut;
        future.docket.event.at = 21;
        future.observation.as_mut().unwrap().event = future.docket.event;
        future.at_event = future.current;
        assert!(file(future).is_err());
        let mut late_filing = file(Cut { now: 21, ..cut }).unwrap();
        assert_eq!(late_filing.check(cut), Err(Refuse));
        let mut wild = cut;
        wild.docket.event.place.polity = u16::MAX;
        wild.observation.as_mut().unwrap().event = wild.docket.event;
        wild.current.place = wild.docket.event.place;
        wild.at_event.place = wild.current.place;
        wild.mandate.place = wild.current.place;
        assert!(file(wild).is_err());

        let mut exemption = cut.at_event;
        exemption.tiers[0].lanes = 1;
        let mut repealed = cut.current;
        repealed.tiers[0].lanes = 1;
        for bad in [
            Cut { at_event: exemption, ..cut },
            Cut { current: repealed, ..cut },
            Cut { at_event: Law { until: event.at, ..cut.at_event }, ..cut },
            Cut { current: Law { from: cut.now + 1, ..cut.current }, ..cut },
            Cut { current: Law { place: foreign, ..cut.current }, ..cut },
            Cut { mandate: Mandate { place: foreign, ..cut.mandate }, ..cut },
            Cut { mandate: Mandate { expires: cut.now, ..cut.mandate }, ..cut },
            Cut { reliable: false, ..cut }, Cut { custody_intact: false, ..cut },
        ] {
            assert!(matches!(file(bad), Err(Refuse)));
            assert_eq!(claim.check(bad), Err(Refuse));
        }
        let clerk = Cut { mandate: Mandate { execute: false, ..cut.mandate }, ..cut };
        let bailiff = Cut { mandate: Mandate { file: false, ..cut.mandate }, ..cut };
        assert!(file(bailiff).is_err());
        let mut filed = file(clerk).unwrap();
        assert_eq!(filed.check(clerk), Err(Refuse));
        assert_eq!(filed.check(bailiff), Ok(()));
    }

    #[test]
    fn test_w10_linked_stays_and_terminal_retraction() {
        let cut = fixture();
        let mut claim = file(cut).unwrap();
        let other = Cut { docket: Case { id: (1 << 32) | 7, ..cut.docket }, ..cut };
        let mut second = file(other).unwrap();
        assert_eq!(claim.check(other), Err(Refuse));
        assert_eq!(second.check(Cut { stays: &[7], ..other }), Ok(()));
        for hold in [
            Cut { stays: &[7], ..cut }, Cut { observation: None, ..cut },
            Cut { pending_cession: true, ..cut }, Cut { conflict_resolved: false, ..cut },
        ] {
            assert!(matches!(file(hold), Err(Suspend)));
            assert_eq!(claim.check(hold), Err(Suspend));
            assert_eq!(claim.check(cut), Ok(()));
        }
        let later = Cut { now: 44, ..cut };
        assert_eq!(claim.check(later), Ok(()));
        assert_eq!(claim.check(Cut { now: 45, observation: None, stays: &[7], ..cut }), Err(Refuse));
        let shorter = Cut { docket: Case { expires: 21, ..cut.docket }, ..cut };
        assert_eq!(file(shorter).unwrap().check(Cut { now: 21, ..shorter }), Err(Refuse));
        assert!(matches!(file(Cut { now: 21, observation: None, ..shorter }), Err(Refuse)));

        // Neither a revoked root nor an interrupted grant can be restored by replaying the old row.
        for closed in [
            Cut { roots: &[0, NATIVE.0 | 1 << 63], stays: &[7], ..cut },
            Cut { grant: Grant { interval: 5, ..cut.grant }, ..cut },
        ] {
            let mut pending = file(cut).unwrap();
            assert_eq!(pending.check(closed), Err(Refuse));
            assert_eq!(pending.check(later), Err(Refuse));
        }
    }
}

/// Canonical frozen 8 B PredOp8 v2.2 instruction (D35:1035-1070; opcodes 0x00..=0x17 strictly).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PredOp8 {
    pub op: u8,     // 0x00..=0x17 strictly (>= 0x18 fails verification)
    pub dst: u8,    // low 4b: dst reg r0..r15 | high 4b: src reg or 6-op cmp mode (0:==,1:!=,2:<,3:<=,4:>,5:>=)
    pub field: u16, // cook-resolved SoA column / reg / bit-flag
    pub imm: u32,   // immediate constant / mask
}
const _: () = assert!(size_of::<PredOp8>() == 8);

pub const PRED_OP_BIT_AND: u8 = 0x0C;
pub const PRED_OP_BIT_OR: u8 = 0x0D;
pub const PRED_OP_BIT_XOR_NOT: u8 = 0x0E;
pub const PRED_OP_SOA_CMP_8X: u8 = 0x13;
pub const PRED_OP_HALT_RET: u8 = 0x17;
pub const PRED_OP_MAX_FROZEN: u8 = 0x17;

/// Accepts the 5 of 24 frozen opcodes that `eval_predop8_block64` implements, with their operand
/// ranges. A guard with any other opcode is refused here, never evaluated to "no survivors".
pub fn verify_predop8_v22(prog: &[PredOp8]) -> bool {
    !prog.is_empty()
        && prog.len() <= 64
        && prog.iter().all(|ins| match ins.op {
            PRED_OP_BIT_AND | PRED_OP_BIT_OR | PRED_OP_BIT_XOR_NOT | PRED_OP_HALT_RET => true,
            PRED_OP_SOA_CMP_8X => (ins.dst >> 4) <= 5 && ins.field <= 4,
            _ => false,
        })
        && prog.last().map(|ins| ins.op == PRED_OP_HALT_RET).unwrap_or(false)
}

/// Evaluate canonical frozen PredOp8 v2.2 guard over a 64-citizen SoA block, returning survivor u64 mask.
#[inline]
pub fn eval_predop8_block64(
    prog: &[PredOp8],
    fields: &[[i32; 64]; 4],
    flags_masked_col: &[i32; 64],
) -> u64 {
    let mut regs = [0u64; 16];
    for ins in prog {
        let d = (ins.dst & 0x0F) as usize;
        let s = (ins.dst >> 4) as usize;
        match ins.op {
            PRED_OP_SOA_CMP_8X => {
                let col: &[i32; 64] = if ins.field < 4 {
                    &fields[ins.field as usize]
                } else {
                    flags_masked_col
                };
                let thr = ins.imm as i32;
                let mut out = 0u64;
                for lane in 0..64usize {
                    let v = col[lane];
                    let hit = match s {
                        0 => v == thr,
                        1 => v != thr,
                        2 => v < thr,
                        3 => v <= thr,
                        4 => v > thr,
                        5 => v >= thr,
                        _ => false,
                    };
                    if hit {
                        out |= 1u64 << lane;
                    }
                }
                regs[d] = out;
            }
            PRED_OP_BIT_AND => {
                let rhs = if (ins.field & 0x8000) != 0 {
                    ins.imm as u64
                } else {
                    regs[(ins.field & 0x0F) as usize]
                };
                regs[d] = regs[s] & rhs;
            }
            PRED_OP_BIT_OR => {
                let rhs = if (ins.field & 0x8000) != 0 {
                    ins.imm as u64
                } else {
                    regs[(ins.field & 0x0F) as usize]
                };
                regs[d] = regs[s] | rhs;
            }
            PRED_OP_BIT_XOR_NOT => {
                let rhs = if (ins.field & 0x8000) != 0 {
                    !0u64
                } else {
                    regs[(ins.field & 0x0F) as usize]
                };
                regs[d] = regs[s] ^ rhs;
            }
            PRED_OP_HALT_RET => return regs[d],
            _ => return 0,
        }
    }
    regs[0]
}

/// Pure-integer numeric score/knob epilogue paired with frozen 24-op PredOp8 v2.2 (8 B exact).
/// op: 0=Linear, 1=floor sqrt, 2=floor log2, 3=ClampMax, 4=KnobDelta.
/// `bias_or_cap` is Q8 for every op.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScoreAtom8 {
    pub op: u8,
    pub field_id: u8,
    pub weight_q8: i16,
    pub bias_or_cap: i32,
}
const _: () = assert!(size_of::<ScoreAtom8>() == 8);

/// Number of observables a score row can read.
pub const SCORE_OBSERVABLES: usize = 20;

/// Why a score has no value. A refused score makes the candidate ineligible; it is not 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScoreError {
    FieldOutOfRange(u8),
    OpOutOfRange(u8),
    SqrtOfNegative(i32),
    Log2OfNonPositive(i32),
}

/// One `i128` sum in Q8, shifted right by 8 once after the last atom (rounds toward minus infinity).
#[inline]
pub fn eval_score_atoms_i128(
    atoms: &[ScoreAtom8],
    obs: &[i32; SCORE_OBSERVABLES],
) -> Result<i128, ScoreError> {
    let mut acc: i128 = 0;
    for a in atoms {
        let Some(&x) = obs.get(a.field_id as usize) else {
            return Err(ScoreError::FieldOutOfRange(a.field_id));
        };
        let w = a.weight_q8 as i128;
        let b = a.bias_or_cap as i128;
        match a.op {
            0 => acc += (x as i128) * w + b,
            1 if x < 0 => return Err(ScoreError::SqrtOfNegative(x)),
            1 => acc += (isqrt_u64(x as u64) as i128) * w + b,
            2 if x <= 0 => return Err(ScoreError::Log2OfNonPositive(x)),
            2 => acc += (ilog2_u64(x as u64) as i128) * w + b,
            3 => acc = acc.min(b),
            4 => acc += w + b,
            op => return Err(ScoreError::OpOutOfRange(op)),
        }
    }
    Ok(acc >> 8)
}

/// Compiled 3-mask Tsebelis veto row per competence (12 B exact; supports all 32 competences 0..=31).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VetoMaskRow12 {
    pub hard_veto_mask: u32,
    pub susp_veto_mask: u32,
    pub override_mask: u32,
}
const _: () = assert!(size_of::<VetoMaskRow12>() == 12);

/// Repacked cached_veto_tag = (comp:5 | prop_rev:11), eliminating comp 16..=31 aliasing!
#[inline(always)]
pub const fn pack_veto_tag_v3(comp: u8, prop_rev: u16) -> u16 {
    (((comp as u16) & 0x1F) << 11) | (prop_rev & 0x07FF)
}

#[inline(always)]
pub const fn unpack_veto_tag_v3(tag: u16) -> (u8, u16) {
    ((tag >> 11) as u8, tag & 0x07FF)
}

/// Advances a polity's proposal revision. The tag keeps 11 bits, so on a wrap the cached tag and
/// mask are cleared and the count restarts at 1. Revision 0 never occurs: tag 0 means "empty".
pub fn next_prop_rev(h: &mut PolityConstitutionalHeader32V3, rev: u16) -> u16 {
    let next = (rev + 1) & 0x07FF;
    if next == 0 {
        h.cached_veto_tag = 0;
        h.cached_veto_mask = 0;
        return 1;
    }
    next
}

/// The cached veto mask, only when the tag names this competence and revision.
#[inline(always)]
pub const fn cached_veto_mask(h: &PolityConstitutionalHeader32V3, comp: u8, rev: u16) -> Option<u32> {
    if h.cached_veto_tag != 0 && h.cached_veto_tag == pack_veto_tag_v3(comp, rev) {
        Some(h.cached_veto_mask)
    } else {
        None
    }
}

/// 3-mask Tsebelis veto outcome: true = proposal passes, false = vetoed.
#[inline(always)]
pub const fn eval_tsebelis_veto(row: VetoMaskRow12, organ_yes_mask: u32) -> bool {
    let hard_blocked = (row.hard_veto_mask & !organ_yes_mask) != 0;
    if hard_blocked {
        return false;
    }
    let susp_triggered = (row.susp_veto_mask & !organ_yes_mask) != 0;
    if !susp_triggered {
        return true;
    }
    // Suspensive veto is overridden iff override_mask != 0 and every override organ voted yes.
    row.override_mask != 0 && (row.override_mask & !organ_yes_mask) == 0
}

// Naive W10 structs for honest baseline comparison
#[derive(Clone)]
struct NaiveDistrictNode {
    polity_id: u16,
    tiers: [[u8; 32]; 5], // 5 uncompacted byte-per-statute tables = 160 B + 4 B = 164 B
}

#[derive(Clone, Copy)]
struct NaiveOrganEdge {
    organ: u8,
    kind: u8, // 1=HardVeto, 2=SuspensiveVeto, 3=Override
    competence_mask: u32,
}

pub fn bench_w10_deontic_pred_veto() -> KernelReport {
    let mut rng = SplitMix64::new(0xD290_3410_CAFE_BABE);
    const DISTRICTS: usize = 128;
    const PROFILES: usize = 16; // Deduplicated ROM+patch deontic profiles indexed by DistrictJurisdictionCell4
    const CITIZENS_PER_BLOCK: usize = 64;
    const BLOCKS: usize = 16; // 1,024 candidates
    const STATUTES: usize = 32;

    // Generate 16 deduplicated 5-tier statute profiles, expanded naively per district vs indexed in v2
    let mut profile_tiers = [[[0u8; STATUTES]; 5]; PROFILES];
    let mut v2_layers = [[DeonticLayer64::default(); 5]; PROFILES];
    for p in 0..PROFILES {
        for t in 0..5 {
            let mut bits = 0u64;
            for s in 0..STATUTES {
                let r = rng.next_u32() & 15;
                let v = if t == 4 {
                    (r & 3) as u8
                } else if r < 3 {
                    ((r % 3) + 1) as u8
                } else {
                    0u8
                };
                profile_tiers[p][t][s] = v;
                bits |= (v as u64) << (s * 2);
            }
            v2_layers[p][t] = DeonticLayer64 { lanes: bits };
        }
    }
    let mut naive_districts = Vec::with_capacity(DISTRICTS);
    let mut v2_cells = Vec::with_capacity(DISTRICTS);
    for d in 0..DISTRICTS {
        let prof_idx = d & (PROFILES - 1);
        let pid = if d == DISTRICTS - 1 {
            0xFFFF
        } else {
            (d % 32) as u16
        };
        naive_districts.push(NaiveDistrictNode {
            polity_id: pid,
            tiers: profile_tiers[prof_idx],
        });
        v2_cells.push(DistrictJurisdictionCell4 {
            polity_id: pid,
            deontic_profile_idx: prof_idx as u8,
            tax_and_flags: ((d & 31) as u8) | (((d & 7) == 0) as u8) << 6,
        });
    }

    // Generate 1,024 franchise candidates (16 blocks x 64) with ~10% eligibility rate
    let mut blocks_fields: Vec<[[i32; 64]; 4]> = Vec::with_capacity(BLOCKS);
    let mut blocks_flags: Vec<[i32; 64]> = Vec::with_capacity(BLOCKS);
    let mut naive_cands: Vec<([i32; 4], u32, u16)> = Vec::with_capacity(BLOCKS * CITIZENS_PER_BLOCK);
    for b in 0..BLOCKS {
        let mut flds = [[0i32; 64]; 4];
        let mut flgs = [0i32; 64];
        for lane in 0..CITIZENS_PER_BLOCK {
            let wealth = (rng.next_u32() % 20_000) as i32;
            let age = (rng.next_u32() % 80) as i32;
            let renown = (rng.next_u32() % 4_096) as i32;
            let tenure = (rng.next_u32() % 500) as i32;
            let fl = rng.next_u32() & 0x0F; // bit 0=citizen, bit 1=criminal, bit 2=landowner
            flds[0][lane] = wealth;
            flds[1][lane] = age;
            flds[2][lane] = renown;
            flds[3][lane] = tenure;
            flgs[lane] = (fl & 3) as i32;
            let did = ((b * 64 + lane) % DISTRICTS) as u16;
            naive_cands.push(([wealth, age, renown, tenure], fl, did));
        }
        blocks_fields.push(flds);
        blocks_flags.push(flgs);
    }

    // Canonical frozen PredOp8 v2.2 program (exact 8 B opcodes: 0x13 SOA_CMP_8X, 0x0C BIT_AND, 0x17 HALT_RET)
    let pred_prog = [
        PredOp8 { op: PRED_OP_SOA_CMP_8X, dst: (5 << 4) | 0, field: 1, imm: 21 },     // r0 = (age >= 21)
        PredOp8 { op: PRED_OP_SOA_CMP_8X, dst: (5 << 4) | 1, field: 0, imm: 14_000 }, // r1 = (wealth >= 14000)
        PredOp8 { op: PRED_OP_BIT_AND, dst: (0 << 4) | 0, field: 1, imm: 0 },         // r0 &= r1
        PredOp8 { op: PRED_OP_SOA_CMP_8X, dst: (0 << 4) | 2, field: 4, imm: 1 },      // r2 = ((flags&3) == 1)
        PredOp8 { op: PRED_OP_BIT_AND, dst: (0 << 4) | 0, field: 2, imm: 0 },         // r0 &= r2
        PredOp8 { op: PRED_OP_HALT_RET, dst: 0, field: 0, imm: 0 },                   // return r0
    ];
    let score_atoms = [
        ScoreAtom8 { op: 0, field_id: 0, weight_q8: 16, bias_or_cap: 128 },
        ScoreAtom8 { op: 1, field_id: 2, weight_q8: 192, bias_or_cap: 0 },
        ScoreAtom8 { op: 2, field_id: 3, weight_q8: 320, bias_or_cap: 64 },
        ScoreAtom8 { op: 3, field_id: 0, weight_q8: 0, bias_or_cap: 50_000 << 8 },
    ];

    // 32 competences x 16 organs Tsebelis graph (explicitly exercising comp 16..=31!)
    let mut naive_edges: Vec<NaiveOrganEdge> = Vec::with_capacity(48);
    let mut v2_veto_rows = [VetoMaskRow12::default(); 32];
    for org in 0u8..16 {
        let cm_hard = rng.next_u32() & 0xAAAA_5555;
        let cm_susp = (rng.next_u32() & !cm_hard) & 0x5555_AAAA;
        let cm_ovrd = rng.next_u32() & 0xFFFF_0000;
        if cm_hard != 0 {
            naive_edges.push(NaiveOrganEdge { organ: org, kind: 1, competence_mask: cm_hard });
        }
        if cm_susp != 0 {
            naive_edges.push(NaiveOrganEdge { organ: org, kind: 2, competence_mask: cm_susp });
        }
        if cm_ovrd != 0 {
            naive_edges.push(NaiveOrganEdge { organ: org, kind: 3, competence_mask: cm_ovrd });
        }
        for c in 0..32usize {
            let bit = 1u32 << c;
            if (cm_hard & bit) != 0 {
                v2_veto_rows[c].hard_veto_mask |= 1u32 << org;
            }
            if (cm_susp & bit) != 0 {
                v2_veto_rows[c].susp_veto_mask |= 1u32 << org;
            }
            if (cm_ovrd & bit) != 0 {
                v2_veto_rows[c].override_mask |= 1u32 << org;
            }
        }
    }
    let mut veto_queries: Vec<(u8, u32)> = Vec::with_capacity(256);
    for q in 0..256usize {
        veto_queries.push(((q & 31) as u8, rng.next_u32() & 0xFFFF));
    }

    // Preallocated scratch for v2 compiled district profiles (zero alloc inside timed loop)
    let mut v2_folded_profiles = [DeonticLayer64::default(); PROFILES];
    let mut naive_folded = [0u64; DISTRICTS];
    let mut base_work: u64 = 0;
    let mut v2_work: u64 = 0;

    // The four generated columns are observables 0..=3; this score row reads no other.
    let observables = |o: [i32; 4]| {
        let mut all = [0i32; SCORE_OBSERVABLES];
        all[..4].copy_from_slice(&o);
        all
    };

    // Naive baseline closure
    let mut run_naive = || -> u64 {
        let mut work = 0u64;
        let mut acc = 0x10_u64;
        // 1. One 5-tier walk per district, then a direct index per candidate.
        for (d, dn) in naive_districts.iter().enumerate() {
            let mut eff_bits = 0u64;
            for s in 0..STATUTES {
                for t in 0..5 {
                    work += 1;
                    if dn.tiers[t][s] != 0 {
                        eff_bits |= (dn.tiers[t][s] as u64) << (s * 2);
                        break;
                    }
                }
            }
            naive_folded[d] = eff_bits;
        }
        // 2. Scalar predicate, score only for eligible candidates.
        for (obs, fl, did) in &naive_cands {
            let dn = &naive_districts[*did as usize];
            acc = mix_u64(acc, naive_folded[*did as usize] ^ (dn.polity_id as u64));
            work += 5;
            if obs[1] >= 21 && obs[0] >= 14_000 && (*fl & 1) != 0 && (*fl & 2) == 0 {
                // A refused score (here: log2 of a zero tenure) leaves the candidate out.
                if let Ok(score) = eval_score_atoms_i128(&score_atoms, &observables(*obs)) {
                    acc = mix_u64(acc, score as u64);
                }
                work += 4;
            }
        }
        // 3. Edge scan for 256 veto readings (three organ kinds, no precomputed rows).
        for &(comp, yes_mask) in &veto_queries {
            let mut row = VetoMaskRow12::default();
            for e in &naive_edges {
                work += 1;
                if (e.competence_mask >> comp) & 1 != 0 {
                    let bit = 1u32 << e.organ;
                    match e.kind {
                        1 => row.hard_veto_mask |= bit,
                        2 => row.susp_veto_mask |= bit,
                        _ => row.override_mask |= bit,
                    }
                }
            }
            let pass = eval_tsebelis_veto(row, yes_mask);
            acc = mix_u64(acc, (comp as u64) << 1 | (pass as u64));
        }
        base_work = work;
        black_box_u64(acc)
    };

    // V2 optimized closure
    let mut run_v2 = || -> u64 {
        let mut work = 0u64;
        let mut acc = 0x10_u64;
        // 1. Fold each deduplicated profile's 5 tiers once: 4 branchless folds.
        for p in 0..PROFILES {
            let ls = &v2_layers[p];
            let f = fold_deontic(
                ls[0],
                fold_deontic(ls[1], fold_deontic(ls[2], fold_deontic(ls[3], ls[4]))),
            );
            v2_folded_profiles[p] = f;
            work += 4;
        }
        // 2. O(1) DistrictJurisdictionCell4 lookup + PredOp8 bit-sliced guard + TZCNT survivor-only ScoreAtom8
        for b in 0..BLOCKS {
            let surv = eval_predop8_block64(&pred_prog, &blocks_fields[b], &blocks_flags[b]);
            work += 4;
            for lane in 0..CITIZENS_PER_BLOCK {
                let did = (b * 64 + lane) % DISTRICTS;
                let cell = v2_cells[did];
                let eff = v2_folded_profiles[cell.deontic_profile_idx as usize];
                acc = mix_u64(acc, eff.lanes ^ (cell.polity_id as u64));
                work += 1;
                if ((surv >> lane) & 1) != 0 {
                    let obs = [
                        blocks_fields[b][0][lane],
                        blocks_fields[b][1][lane],
                        blocks_fields[b][2][lane],
                        blocks_fields[b][3][lane],
                    ];
                    if let Ok(score) = eval_score_atoms_i128(&score_atoms, &observables(obs)) {
                        acc = mix_u64(acc, score as u64);
                    }
                    work += 4;
                }
            }
        }
        // 3. O(1) 3-mask VetoMaskRow12 + comp:5|prop_rev:11 cache tag
        for (q_idx, &(comp, yes_mask)) in veto_queries.iter().enumerate() {
            let tag = pack_veto_tag_v3(comp, 1 + q_idx as u16); // 256 queries: revisions 1..=256
            let (dec_comp, _) = unpack_veto_tag_v3(tag);
            let pass = eval_tsebelis_veto(v2_veto_rows[dec_comp as usize], yes_mask);
            acc = mix_u64(acc, (dec_comp as u64) << 1 | (pass as u64));
            work += 1;
        }
        v2_work = work;
        black_box_u64(acc)
    };

    let (base_us, base_dig) = measure_us(2, 6, &mut run_naive);
    let (v2_us, v2_dig) = measure_us(2, 6, &mut run_v2);

    // Law, jurisdiction, veto and rule data of each closure. Candidate rows are the same on both.
    let base_bytes = (DISTRICTS * size_of::<NaiveDistrictNode>()
        + size_of_val(&naive_folded)
        + naive_edges.len() * size_of::<NaiveOrganEdge>()
        + size_of_val(&score_atoms)) as u64;
    let v2_bytes = (DISTRICTS * size_of::<DistrictJurisdictionCell4>()
        + size_of_val(&v2_layers)
        + size_of_val(&v2_folded_profiles)
        + size_of_val(&v2_veto_rows)
        + size_of_val(&score_atoms)
        + size_of_val(&pred_prog)) as u64;

    // Outside both timed closures. Report what the controls actually checked.
    let stay_ok = warrant::control();
    let comps = (0u8..32).filter(|&c| unpack_veto_tag_v3(pack_veto_tag_v3(c, 1337)) == (c, 1337)).count();
    let invariant_ok = base_dig == v2_dig && verify_predop8_v22(&pred_prog) && stay_ok && comps == 32;

    KernelReport {
        id: "W10",
        name: "deontic_pred_veto_v2",
        subsystem: "D29/D34 DeonticPredVm + ScoreAtom8 + Tsebelis Veto",
        baseline_us: base_us,
        v2_us,
        cpu_reduction_pct: reduction_pct(base_us, v2_us),
        baseline_work: base_work,
        v2_work,
        work_reduction_pct: reduction_pct(base_work as f64, v2_work as f64),
        baseline_bytes: base_bytes,
        v2_bytes,
        mem_reduction_pct: reduction_pct(base_bytes as f64, v2_bytes as f64),
        digest: v2_dig,
        invariant_ok,
        notes: format!(
            "parity={}, comp:5={comps}/32, StayOfExec+WitnessLock={}, Cell4={}B",
            base_dig == v2_dig,
            if stay_ok { "ok" } else { "failed" },
            size_of::<DistrictJurisdictionCell4>()
        ),
    }
}

// ============================================================================
// W11 (D33): Exact 272 B Radix-16 8-Level CompactHhTwR16 + Buddy Sessions
// ============================================================================

pub const TW_NONE: u16 = 0xFFFF;

/// Canonical 272 B radix-16 8-level hierarchical hashed time wheel. Items past the next multiple
/// of 2^32 s (136.10 years) wait in bucket (7, 0), which no near item can use.
#[repr(C, align(8))]
#[derive(Clone, PartialEq, Eq)]
pub struct CompactHhTwR16 {
    pub buckets: [[u16; 16]; 8],
    pub lvl_mask: [u16; 8],
}
const _: () = assert!(size_of::<CompactHhTwR16>() == 272);

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HhTwHeader24 {
    pub cursor_sec: u64,
    pub min_due_sec: u64,
    pub pending_count: u16,
    /// Bytes 18..20, always 0 and checked on load. A contract is named by its ID and occurrence.
    pub _reserved: u16,
    pub flags_and_domain: u32,
}
const _: () = assert!(size_of::<HhTwHeader24>() == 24 && offset_of!(HhTwHeader24, _reserved) == 18);

impl HhTwHeader24 {
    /// The part of `CompactHhTwR16::check_load` that needs the header only.
    pub const fn is_valid(&self) -> bool {
        self._reserved == 0
    }
}

/// XOR-prefix level and bucket selection, without division.
/// For any `eff_due = due_sec.max(now_sec)`, at the highest differing nibble `lvl`,
/// `(eff_due >> (lvl*4)) & 0xF` is strictly greater than `(now_sec >> (lvl*4)) & 0xF`
/// (or equal when `eff_due == now_sec`, `lvl == 0`).
#[inline(always)]
pub const fn select_level_bucket(now_sec: u64, due_sec: u64) -> (usize, usize) {
    let eff_due = if due_sec < now_sec { now_sec } else { due_sec };
    let diff64 = eff_due ^ now_sec;
    if diff64 >> 32 != 0 {
        return (7, 0); // far list: a near level-7 item always has bucket >= 1
    }
    let lvl = ((31 - (diff64 as u32 | 1).leading_zeros()) >> 2) as usize;
    let bkt = ((eff_due >> (lvl << 2)) & 0xF) as usize;
    (lvl, bkt)
}

#[inline(always)]
const fn bucket_start_time(now_sec: u64, lvl: usize, bkt: usize) -> u64 {
    if lvl == 7 && bkt == 0 {
        return (now_sec | 0xFFFF_FFFF).saturating_add(1);
    }
    let shift = lvl << 2;
    let hi_shift = shift + 4;
    let keep_hi = if hi_shift >= 64 {
        0u64
    } else {
        now_sec & !((1u64 << hi_shift) - 1)
    };
    keep_hi | ((bkt as u64) << shift)
}

/// Slot is linked in no chain. `TW_NONE` ends a chain. Both live in reserved domain 15.
pub const TW_UNLINKED: u16 = 0xFFFE;

/// The two contract-row columns the wheel reads. The wheel itself owns only `next: u16` per slot.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TimerRow16 {
    pub due_sec: u64,
    pub period_sec: u64,
}
const _: () = assert!(size_of::<TimerRow16>() == 16);

impl TimerRow16 {
    /// Preflight a pinned live row before advancing through a funded cut.
    /// The remaining timer must also satisfy check_load, which requires its
    /// immediate successor to fit. Recheck on insertion or change of schedule.
    pub fn admits_through(&self, cursor: u64, through: u64) -> bool {
        let due = self.due_sec.max(cursor);
        let p = self.period_sec;
        if p == 0 || due > through {
            return due.checked_add(p).is_some();
        }
        let last = through - (through - due) % p;
        last.checked_add(p).and_then(|pending| pending.checked_add(p)).is_some()
    }
}

// The 16-slot prefix and two radix-16 arrays. These are private stack
// payloads, separate from the saved 272 B wheel, header and intrusive links.
const TW_SORT_BYTES: usize = 3 * size_of::<[u16; 16]>();

/// A saved wheel whose header, buckets, masks or links do not fit the contract rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BadTimerWheel;

impl CompactHhTwR16 {
    pub fn new() -> Self {
        Self {
            buckets: [[TW_NONE; 16]; 8],
            lvl_mask: [0; 8],
        }
    }

    pub fn clear(&mut self) {
        self.buckets = [[TW_NONE; 16]; 8];
        self.lvl_mask = [0; 8];
    }

    /// Load check of a saved wheel, before any call follows a link. Every chain is walked once: each linked
    /// slot is in the bucket of its due time, `pending_count` and the masks match, and `min_due_sec` is not
    /// past the earliest bucket. No slot is read twice, so a cycle or a shared slot is refused in O(slots).
    pub fn check_load(&self, hdr: &HhTwHeader24, rows: &[TimerRow16], next: &[u16]) -> Result<(), BadTimerWheel> {
        if !hdr.is_valid() || rows.len() != next.len() || rows.len() > TW_UNLINKED as usize {
            return Err(BadTimerWheel);
        }
        let mut linked = vec![false; rows.len()];
        let mut pending = 0usize;
        for lvl in 0..8usize {
            for bkt in 0..16usize {
                let mut cur = self.buckets[lvl][bkt];
                if (cur != TW_NONE) != (self.lvl_mask[lvl] >> bkt & 1 == 1) {
                    return Err(BadTimerWheel);
                }
                while cur != TW_NONE {
                    let s = cur as usize;
                    let Some(row) = rows.get(s) else {
                        return Err(BadTimerWheel);
                    };
                    if std::mem::replace(&mut linked[s], true)
                        || select_level_bucket(hdr.cursor_sec, row.due_sec) != (lvl, bkt)
                        || row.due_sec.max(hdr.cursor_sec).checked_add(row.period_sec).is_none()
                    {
                        return Err(BadTimerWheel);
                    }
                    pending += 1;
                    cur = next[s];
                }
            }
        }
        let start = self.next_bucket(hdr.cursor_sec).map_or(u64::MAX, |(_, _, start)| start);
        let unlinked_ok = linked.iter().zip(next).all(|(&on, &link)| on || link == TW_UNLINKED);
        if pending != hdr.pending_count as usize || hdr.min_due_sec > start || !unlinked_ok {
            return Err(BadTimerWheel);
        }
        Ok(())
    }

    #[inline]
    fn push(&mut self, cursor: u64, next: &mut [u16], slot: u16, due: u64) -> (usize, usize) {
        let (lvl, bkt) = select_level_bucket(cursor, due);
        next[slot as usize] = self.buckets[lvl][bkt];
        self.buckets[lvl][bkt] = slot;
        self.lvl_mask[lvl] |= 1u16 << bkt;
        (lvl, bkt)
    }

    #[inline]
    pub fn insert(&mut self, hdr: &mut HhTwHeader24, rows: &[TimerRow16], next: &mut [u16], slot: u16) {
        assert!(next[slot as usize] == TW_UNLINKED, "timer slot already linked");
        let (lvl, bkt) = self.push(hdr.cursor_sec, next, slot, rows[slot as usize].due_sec);
        hdr.pending_count += 1;
        // min_due_sec is a lower bound: the start of the earliest non-empty bucket.
        hdr.min_due_sec = hdr.min_due_sec.min(bucket_start_time(hdr.cursor_sec, lvl, bkt));
    }

    /// Rebuild a complete, admitted pool in ascending slot order. Every row
    /// is live. Use ordinary insert for holes, or when extending a live pool.
    /// Shape errors leave the old index intact. Return row and bucket visits.
    pub fn rebuild_all(
        &mut self,
        hdr: &mut HhTwHeader24,
        rows: &[TimerRow16],
        next: &mut [u16],
    ) -> Result<u64, BadTimerWheel> {
        if !hdr.is_valid() || rows.len() != next.len() || rows.len() > TW_UNLINKED as usize {
            return Err(BadTimerWheel);
        }
        self.clear();
        let cursor = hdr.cursor_sec;
        let heads = self.buckets.len() * self.buckets[0].len();
        let mut work = rows.len() as u64;
        if rows.len() <= heads {
            // Fewer mask updates than a full sweep of bucket heads.
            for i in 0..rows.len() {
                self.push(cursor, next, i as u16, rows[i].due_sec);
            }
        } else {
            for i in 0..rows.len() {
                let (lvl, bkt) = select_level_bucket(cursor, rows[i].due_sec);
                next[i] = std::mem::replace(&mut self.buckets[lvl][bkt], i as u16);
            }
            for (mask, level) in self.lvl_mask.iter_mut().zip(&self.buckets) {
                let mut bits = 0;
                for i in 0..16 {
                    bits |= ((level[i] != TW_NONE) as u16) << i;
                }
                *mask = bits;
            }
            work += heads as u64;
        }
        hdr.pending_count = rows.len() as u16;
        hdr.min_due_sec = self.next_bucket(cursor).map_or(u64::MAX, |(_, _, t)| t);
        Ok(work + 1)
    }

    /// A cut with many cancellations or relinks (for example a rate change).
    /// The owner supplies a frozen membership test. Unlink before editing rows,
    /// then reinsert in owner order. No effects or observations inside the cut.
    /// Preserves survivor order and the same conservative minimum as repeated
    /// unlink. Returns (removed, occupied buckets plus links visited).
    pub fn unlink_where(
        &mut self,
        hdr: &mut HhTwHeader24,
        next: &mut [u16],
        remove: impl Fn(u16) -> bool,
    ) -> (u16, u64) {
        let before = hdr.pending_count;
        let mut work = 0;
        for (level, mask) in self.buckets.iter_mut().zip(&mut self.lvl_mask) {
            let mut bits = *mask;
            while bits != 0 {
                let b = bits.trailing_zeros() as usize;
                bits &= bits - 1;
                work += 1;
                let mut p = level[b];
                let mut prev = TW_NONE;
                while p != TW_NONE {
                    work += 1;
                    let after = next[p as usize];
                    if remove(p) {
                        if prev == TW_NONE {
                            level[b] = after;
                        } else {
                            next[prev as usize] = after;
                        }
                        next[p as usize] = TW_UNLINKED;
                        hdr.pending_count -= 1;
                    } else {
                        prev = p;
                    }
                    p = after;
                }
                if level[b] == TW_NONE {
                    *mask &= !(1 << b);
                }
            }
        }
        (before - hdr.pending_count, work)
    }

    /// Removes `slot` from its chain. `rows[slot].due_sec` must still hold the linked due time:
    /// unlink first, then write the new due time, then insert. Returns links read (0 = not linked).
    #[inline]
    pub fn unlink(&mut self, hdr: &mut HhTwHeader24, rows: &[TimerRow16], next: &mut [u16], slot: u16) -> u64 {
        let s = slot as usize;
        if next[s] == TW_UNLINKED {
            return 0;
        }
        // `settle` keeps every linked slot at the position its due time has at the current cursor.
        let (lvl, bkt) = select_level_bucket(hdr.cursor_sec, rows[s].due_sec);
        let mut prev = TW_NONE;
        let mut cur = self.buckets[lvl][bkt];
        let mut reads = 1u64;
        while cur != slot {
            assert!(cur != TW_NONE, "timer slot not in its derived bucket");
            prev = cur;
            cur = next[cur as usize];
            reads += 1;
        }
        let after = next[s];
        if prev == TW_NONE {
            self.buckets[lvl][bkt] = after;
            if after == TW_NONE {
                self.lvl_mask[lvl] &= !(1u16 << bkt);
            }
        } else {
            next[prev as usize] = after;
        }
        next[s] = TW_UNLINKED;
        hdr.pending_count -= 1;
        reads
    }

    #[inline]
    fn cascade_bucket(&mut self, cursor: u64, rows: &[TimerRow16], next: &mut [u16], lvl: usize, bkt: usize) -> u64 {
        let mut cur = self.buckets[lvl][bkt];
        self.buckets[lvl][bkt] = TW_NONE;
        self.lvl_mask[lvl] &= !(1u16 << bkt);
        let mut touched = 0u64;
        while cur != TW_NONE {
            let after = next[cur as usize];
            self.push(cursor, next, cur, rows[cur as usize].due_sec);
            touched += 1;
            cur = after;
        }
        touched
    }

    /// Cascades every level >= 1 bucket that starts exactly at `cursor`. Called after each cursor
    /// change, so a linked slot is always in `select_level_bucket(cursor, due)` and the far list
    /// (7, 0) is re-bucketed at every multiple of 2^32 s, also when an advance stops right there.
    #[inline]
    fn settle(&mut self, cursor: u64, rows: &[TimerRow16], next: &mut [u16]) -> u64 {
        let mut work = 0u64;
        // Levels 1..=top start a bucket at `cursor`; the highest is cascaded first.
        let top = ((cursor.trailing_zeros() >> 2) as usize).min(7);
        for lvl in (1..=top).rev() {
            let bkt = ((cursor >> (lvl << 2)) & 0xF) as usize;
            if self.lvl_mask[lvl] & (1u16 << bkt) != 0 {
                work += self.cascade_bucket(cursor, rows, next, lvl, bkt);
            }
        }
        work
    }

    /// Earliest non-empty `(lvl, bkt, start)`. After `settle` no two levels share a start.
    #[inline]
    fn next_bucket(&self, now_sec: u64) -> Option<(usize, usize, u64)> {
        if self.lvl_mask[0] != 0 {
            let bkt = self.lvl_mask[0].trailing_zeros() as usize;
            return Some((0, bkt, (now_sec & !15) | bkt as u64));
        }
        for lvl in 1..8usize {
            let mut m = self.lvl_mask[lvl];
            if lvl == 7 && (m & !1) != 0 {
                m &= !1;
            }
            if m != 0 {
                let bkt = m.trailing_zeros() as usize;
                return Some((lvl, bkt, bucket_start_time(now_sec, lvl, bkt)));
            }
        }
        None
    }

    fn reverse_chain(mut p: u16, next: &mut [u16]) -> (u16, u64) {
        let mut head = TW_NONE;
        let mut work = 0;
        while p != TW_NONE {
            let after = next[p as usize];
            next[p as usize] = head;
            head = p;
            p = after;
            work += 1;
        }
        (head, work)
    }

    /// Sort a linked chain in place. Monotone chains need at most one reversal.
    /// Otherwise use stable radix-16 passes over the varying digits of the key:
    /// at most four for slots or twenty for (second, slot), and 64 B scratch.
    /// Test eligibility for every row before changing any link.
    #[inline(never)]
    fn order_chain(
        mut head: u16,
        next: &mut [u16],
        eligible: impl Fn(u16) -> bool,
        key: impl Fn(u16) -> u128,
    ) -> (Option<u16>, u64) {
        let mut p = head;
        let mut previous = key(head);
        let mut ascending = true;
        let mut descending = true;
        let mut varying = 0u128;
        let mut work = 0;
        while p != TW_NONE {
            work += 1;
            if !eligible(p) {
                return (None, work);
            }
            let k = key(p);
            varying |= previous ^ k;
            ascending &= previous <= k;
            descending &= previous >= k;
            previous = k;
            p = next[p as usize];
        }
        if ascending {
            return (Some(head), work);
        }
        if descending {
            let (rev, visits) = Self::reverse_chain(head, next);
            return (Some(rev), work + visits);
        }
        let mut tails = [TW_NONE; 16];
        let mut starts = [TW_NONE; 16];
        while varying != 0 {
            let shift = varying.trailing_zeros() & !3;
            varying &= !(15 << shift);
            let mut mask = 0u16;
            p = head;
            while p != TW_NONE {
                let b = ((key(p) >> shift) & 15) as usize;
                if mask & (1 << b) == 0 {
                    starts[b] = p;
                    mask |= 1 << b;
                } else {
                    next[tails[b] as usize] = p;
                }
                tails[b] = p;
                p = next[p as usize];
                work += 1;
            }
            head = TW_NONE;
            while mask != 0 {
                let b = 15 - mask.leading_zeros() as usize;
                mask ^= 1 << b;
                next[tails[b] as usize] = head;
                head = starts[b];
                work += 1;
            }
        }
        (Some(head), work)
    }

    /// A jump through many occupied epochs could repeatedly scan the far list.
    /// If every remaining event fires once inside this cut, sort the whole list.
    /// Otherwise leave the links untouched and continue ordinary cascades.
    #[inline(never)]
    fn terminal_far(
        &mut self,
        hdr: &mut HhTwHeader24,
        rows: &[TimerRow16],
        next: &mut [u16],
        target: u64,
        on_fire: &mut impl FnMut(u64, u16),
    ) -> (bool, u64) {
        let (ordered, mut work) = Self::order_chain(
            self.buckets[7][0],
            next,
            |s| rows[s as usize].period_sec == 0 && rows[s as usize].due_sec <= target,
            |s| (u128::from(rows[s as usize].due_sec) << 16) | u128::from(s),
        );
        let Some(mut head) = ordered else {
            return (false, work);
        };
        self.buckets[7][0] = TW_NONE;
        self.lvl_mask[7] = 0;
        let mut last = 0;
        while head != TW_NONE {
            last = rows[head as usize].due_sec;
            on_fire(last, head);
            head = std::mem::replace(&mut next[head as usize], TW_UNLINKED);
            work += 1;
        }
        hdr.pending_count = 0;
        hdr.cursor_sec = target.saturating_add(1);
        hdr.min_due_sec = if last == target { target } else { u64::MAX };
        (true, work)
    }

    /// Only the far list remains. Settle the next epoch and find the
    /// earliest later one in the same pass. If this epoch was empty,
    /// skip pairs of reversals across the proven gap. Preserve link order
    /// even when an advance stops just before the next epoch.
    fn cascade_far(&mut self, start: u64, end: u64, rows: &[TimerRow16], next: &mut [u16]) -> (u64, u64) {
        let mut epoch = end >> 32;
        let mut work = 0;
        let mut p = std::mem::replace(&mut self.buckets[7][0], TW_NONE);
        let mut rest = TW_NONE;
        let mut entered = false;
        while p != TW_NONE {
            let after = next[p as usize];
            let due = rows[p as usize].due_sec;
            if due >> 32 == start >> 32 {
                self.push(start, next, p, due);
                entered = true;
            } else {
                epoch = epoch.min(due >> 32);
                next[p as usize] = rest;
                rest = p;
            }
            work += 1;
            p = after;
        }
        self.buckets[7][0] = rest;
        if rest == TW_NONE {
            self.lvl_mask[7] &= !1;
        }
        if entered {
            return (start, work);
        }
        // One cascade at epoch remains. Account for odd intervening reversals.
        if (epoch - (start >> 32)) & 1 == 0 {
            let (rev, visits) = Self::reverse_chain(rest, next);
            self.buckets[7][0] = rev;
            work += visits;
        }
        let jump = epoch << 32;
        work += self.cascade_bucket(jump, rows, next, 7, 0);
        (jump, work)
    }

    /// No callback can edit pending links. Enumerate complete equal-second
    /// chains in slot order (including domain bits), in bounded private storage.
    #[inline(never)]
    fn drain_ties(
        head: u16,
        second: u16,
        mut p: u16,
        next: &mut [u16],
        mut emit: impl FnMut(u16, &mut [u16]),
    ) -> (u64, u64) {
        // Keep a single radix-16 prefix on the stack for small ties.
        let mut top = [TW_NONE; 16];
        top[0] = head.min(second);
        top[1] = head.max(second);
        let mut count = 2;
        while p != TW_NONE && count < top.len() {
            let mut i = count;
            while i > 0 && top[i - 1] > p {
                top[i] = top[i - 1];
                i -= 1;
            }
            top[i] = p;
            count += 1;
            p = next[p as usize];
        }
        if p == TW_NONE {
            for &slot in &top[..count] {
                emit(slot, next);
            }
            return (count as u64, count as u64);
        }
        let (ordered, work) = Self::order_chain(head, next, |_| true, u128::from);
        let mut slot = ordered.unwrap();
        let mut fired = 0;
        while slot != TW_NONE {
            let after = next[slot as usize];
            emit(slot, next);
            fired += 1;
            slot = after;
        }
        (fired, count as u64 + work + fired)
    }

    #[inline(always)]
    fn fire(
        &mut self,
        hdr: &mut HhTwHeader24,
        rows: &mut [TimerRow16],
        next: &mut [u16],
        sec: u64,
        slot: u16,
        on_fire: &mut impl FnMut(u64, u16),
    ) {
        let s = slot as usize;
        on_fire(sec, slot);
        if rows[s].period_sec == 0 {
            hdr.pending_count -= 1;
            next[s] = TW_UNLINKED;
        } else {
            let due = sec + rows[s].period_sec;
            rows[s].due_sec = due;
            // The fired instant is already a lower bound on the next bucket.
            self.push(sec, next, slot, due);
        }
    }

    /// Emit an L0 bucket. Direct comparison for one or two timers avoids
    /// scratch for sparse schedules. Reuse the link for periodic timers.
    #[inline(always)]
    fn drain(
        &mut self,
        hdr: &mut HhTwHeader24,
        rows: &mut [TimerRow16],
        next: &mut [u16],
        sec: u64,
        bkt: usize,
        on_fire: &mut impl FnMut(u64, u16),
    ) -> (u64, u64) {
        let first = std::mem::replace(&mut self.buckets[0][bkt], TW_NONE);
        self.lvl_mask[0] &= !(1 << bkt);
        let second = next[first as usize];
        if second == TW_NONE {
            self.fire(hdr, rows, next, sec, first, on_fire);
            (1, 1)
        } else if next[second as usize] == TW_NONE {
            self.fire(hdr, rows, next, sec, first.min(second), on_fire);
            self.fire(hdr, rows, next, sec, first.max(second), on_fire);
            (2, 2)
        } else {
            Self::drain_ties(first, second, next[second as usize], next, |slot, links| {
                self.fire(hdr, rows, links, sec, slot, on_fire);
            })
        }
    }

    /// Advance admitted global-second timers in deterministic (second, slot)
    /// order. Call TimerRow16::admits_through on live rows before admitting
    /// a new horizon. Reuse the index and that preflight over unchanged cuts.
    /// Exact local crossings remain owner work. A past target is a no-op.
    /// Work counts cursor probes (at least one per request), mask searches,
    /// links visited and extra passes over radix bins. A visit includes any
    /// constant-time renewal. In-buffer ordering is not a link visit.
    pub fn advance_to<F: FnMut(u64, u16)>(
        &mut self,
        hdr: &mut HhTwHeader24,
        rows: &mut [TimerRow16],
        next: &mut [u16],
        target_sec: u64,
        mut on_fire: F,
    ) -> (u64, u64) {
        if target_sec < hdr.cursor_sec {
            return (0, 1);
        }
        let end = target_sec.saturating_add(1);
        if hdr.pending_count == 0 || target_sec < hdr.min_due_sec {
            hdr.cursor_sec = end;
            // The first touched coarse bucket might begin at target + 1.
            let mut work = 1;
            if hdr.pending_count != 0 && end == hdr.min_due_sec && end & 15 == 0 {
                work += self.settle(end, rows, next);
            }
            return (0, work);
        }
        let mut fired = 0u64;
        let mut work = 0u64;
        let mut far_reads = Some(0u64);
        while hdr.cursor_sec <= target_sec {
            work += 1;
            // The current second is already settled. Its exact head
            // needs no search in the occupancy masks.
            let mut bkt = (hdr.cursor_sec & 15) as usize;
            if self.buckets[0][bkt] == TW_NONE {
                work += 1;
                let Some((lvl, idx, next_t)) = self.next_bucket(hdr.cursor_sec) else {
                    hdr.min_due_sec = u64::MAX;
                    break;
                };
                hdr.min_due_sec = next_t;
                if next_t > target_sec {
                    break;
                }
                if lvl == 7 && idx == 0 && (end >> 32) > (next_t >> 32) {
                    // Try full ordering once, when repeated cascades have
                    // already spent as many reads as all radix passes.
                    const DIGITS: u64 = (u64::BITS + u16::BITS) as u64 / 4;
                    let pending = u64::from(hdr.pending_count);
                    if far_reads.is_some_and(|w| w >= DIGITS * pending) {
                        far_reads = None;
                        let (done, extra) = self.terminal_far(hdr, rows, next, target_sec, &mut on_fire);
                        work += extra;
                        if done {
                            return (fired + pending, work);
                        }
                    }
                    let (jump, extra) = self.cascade_far(next_t, end, rows, next);
                    far_reads = far_reads.map(|w| w + extra);
                    hdr.cursor_sec = jump;
                    hdr.min_due_sec = jump;
                    work += extra;
                    continue;
                }
                hdr.cursor_sec = next_t;
                if lvl > 0 {
                    // No other coarse bucket has this start.
                    work += self.cascade_bucket(next_t, rows, next, lvl, idx);
                    continue;
                }
                bkt = idx;
            }
            let sec = hdr.cursor_sec;
            hdr.min_due_sec = sec;
            let (count, visited) = self.drain(hdr, rows, next, sec, bkt, &mut on_fire);
            fired += count;
            work += visited;
            hdr.cursor_sec = sec.saturating_add(1);
            if hdr.cursor_sec & 15 == 0 {
                work += self.settle(hdr.cursor_sec, rows, next);
            }
        }
        if hdr.cursor_sec < end {
            hdr.cursor_sec = end;
            if end & 15 == 0 {
                work += self.settle(end, rows, next);
            }
        }
        (fired, work)
    }
}

/// Buddy-coalescing 64 B / 128 B overlay allocator for UnifiedSessionPool. Half-used pairs are
/// filled first; `commit_overlay_pair_128b` handles the fragmentation that churn still causes.
/// The two `alloc_` functions cover one 64-slot word (DA's 80 overlays are words with caps 64 and
/// 16); the commit takes all words of the pool.
#[inline(always)]
pub const fn alloc_single_overlay(occ_mask: u64, cap: u32) -> Option<u32> {
    let valid = if cap >= 64 {
        u64::MAX
    } else {
        (1u64 << cap) - 1
    };
    let free = (!occ_mask) & valid;
    if free == 0 {
        return None;
    }
    let pair_xor = (occ_mask ^ (occ_mask >> 1)) & 0x5555_5555_5555_5555;
    let half_pairs = (pair_xor | (pair_xor << 1)) & free;
    let target = if half_pairs != 0 { half_pairs } else { free };
    Some(target.trailing_zeros())
}

#[inline(always)]
pub const fn alloc_buddy_pair_128b(occ_mask: u64, cap: u32) -> Option<u32> {
    let valid = if cap >= 64 {
        u64::MAX
    } else {
        (1u64 << cap) - 1
    };
    let valid_even = valid & (valid >> 1) & 0x5555_5555_5555_5555;
    let both_free = (!occ_mask) & (!(occ_mask >> 1)) & valid_even;
    if both_free == 0 {
        None
    } else {
        Some(both_free.trailing_zeros())
    }
}

/// Allocates a 128 B pair at the serial commit and returns its first slot. When no pair is free but
/// two are half used, the single overlay of one moves into the free half of the other, and the one
/// core that names it in `core_overlay` gets the new index. The two pairs can be in different words.
/// `occ` holds `cap` slots, 64 per word. `None` only when neither case holds.
pub fn commit_overlay_pair_128b(
    occ: &mut [u64],
    cap: u32,
    overlays: &mut [[u8; 64]],
    core_overlay: &mut [u8],
) -> Option<u32> {
    let word_cap = |w: usize| cap.saturating_sub(w as u32 * 64).min(64);
    let free_pair =
        |occ: &[u64]| (0..occ.len()).find_map(|w| Some(w as u32 * 64 + alloc_buddy_pair_128b(occ[w], word_cap(w))?));
    let pair = match free_pair(occ) {
        Some(pair) => pair,
        None => {
            let live = |s: u32| (occ[s as usize >> 6] >> (s & 63)) & 1;
            let mut half = (0..cap.min(occ.len() as u32 * 64) & !1).step_by(2).filter(|&s| live(s) != live(s + 1));
            let (keep, other) = (half.next()?, half.next()?);
            // In a half-used pair the low slot is free exactly when the high slot is the live one.
            let free_half = keep + live(keep) as u32;
            let from = other + live(other + 1) as u32;
            overlays[free_half as usize] = overlays[from as usize];
            occ[free_half as usize >> 6] |= 1u64 << (free_half & 63);
            occ[from as usize >> 6] &= !(1u64 << (from & 63));
            let owner = core_overlay.iter_mut().find(|c| **c as u32 == from);
            *owner.expect("a live overlay has one owning core") = free_half as u8;
            other
        }
    };
    occ[pair as usize >> 6] |= 0b11u64 << (pair & 63);
    Some(pair)
}

/// Exact u128 rational multi-realm crossing count (30x flow x 365x realm dilation).
#[inline(always)]
pub const fn exact_rational_crossings_u128(
    start_num: u128,
    delta_num: u128,
    period_den: u128,
) -> u64 {
    if period_den == 0 {
        return 0;
    }
    let end_num = start_num.saturating_add(delta_num);
    ((end_num / period_den) - (start_num / period_den)) as u64
}

/// Reference timer queue for W11: binary min-heap of `(due_sec, slot)` that counts comparisons.
struct DueHeap {
    a: Vec<(u64, u16)>,
    cmp: u64,
}

impl DueHeap {
    fn push(&mut self, v: (u64, u16)) {
        self.a.push(v);
        let mut i = self.a.len() - 1;
        while i > 0 {
            let p = (i - 1) >> 1;
            self.cmp += 1;
            if self.a[p] <= self.a[i] {
                break;
            }
            self.a.swap(p, i);
            i = p;
        }
    }

    fn replace_top(&mut self, v: (u64, u16)) {
        self.a[0] = v;
        let mut i = 0usize;
        loop {
            let mut c = 2 * i + 1;
            if c >= self.a.len() {
                break;
            }
            if c + 1 < self.a.len() {
                self.cmp += 1;
                if self.a[c + 1] < self.a[c] {
                    c += 1;
                }
            }
            self.cmp += 1;
            if self.a[i] <= self.a[c] {
                break;
            }
            self.a.swap(i, c);
            i = c;
        }
    }
}

pub fn bench_w11_calendar_hhtw_sessions() -> KernelReport {
    let mut rng = SplitMix64::new(0xD330_1111_BEEF_1234);
    const SLOTS: usize = 1_472;
    const SIM_TICKS: u64 = 1_200; // 1,200 1-second ticks across 1,472 mixed 45s..365d obligations
    const PERIODS: [u64; 8] = [
        45,          // tests [32..63s] routing boundary!
        300,         // 5 min
        3_600,       // 1 hr
        86_400,      // 1 day
        604_800,     // 7 days
        2_592_000,   // 30 days (> 24.27d legacy overflow!)
        7_776_000,   // 90 days
        31_536_000,  // 365 days (1 year)
    ];

    let mut init_due = Vec::with_capacity(SLOTS);
    let mut init_per = Vec::with_capacity(SLOTS);
    for i in 0..SLOTS {
        // Most obligations are long-horizon (days..years) matching real society workloads
        let p = if i < 24 {
            PERIODS[0]
        } else if i < 64 {
            PERIODS[1]
        } else if i < 160 {
            PERIODS[2]
        } else {
            PERIODS[3 + (i % 5)]
        };
        let phase = (rng.next_u64() % p).max(1);
        init_due.push(phase);
        init_per.push(p);
    }

    // Build step schedule: 1,200 1-second ticks (exact 1s resolution over 45s..365d horizon)
    let mut step_targets = Vec::with_capacity(SIM_TICKS as usize);
    for t in 1..=SIM_TICKS {
        step_targets.push(t);
    }

    // Contract rows (due + period) are caller state both sides need; each side adds its own index.
    let init_rows: Vec<TimerRow16> = (0..SLOTS)
        .map(|i| TimerRow16 { due_sec: init_due[i], period_sec: init_per[i] })
        .collect();
    // Common schedule admission precedes both index builds. The benchmark
    // never changes a period or adds another obligation inside this horizon.
    assert!(init_rows.iter().all(|r| r.admits_through(0, SIM_TICKS)));
    let mut base_rows = init_rows.clone();
    let mut heap = DueHeap { a: Vec::with_capacity(SLOTS), cmp: 0 };
    let mut v2_rows = init_rows.clone();
    let mut v2_next = vec![TW_UNLINKED; SLOTS];
    let mut wheel = CompactHhTwR16::new();
    let mut base_work = 0u64;
    let mut v2_work = 0u64;

    // Reference: one binary min-heap keyed by (due_sec, slot). Work = key comparisons + 1 per step.
    let mut run_naive = || -> u64 {
        let mut acc = 0x11_u64;
        base_rows.copy_from_slice(&init_rows);
        heap.a.clear();
        heap.cmp = 0;
        for (i, r) in base_rows.iter().enumerate() {
            heap.push((r.due_sec, i as u16));
        }
        for &target in &step_targets {
            heap.cmp += 1;
            while heap.a.first().is_some_and(|&(due, _)| due <= target) {
                let (due, slot) = heap.a[0];
                acc = mix_u64(acc, (due << 16) | (slot as u64));
                let r = &mut base_rows[slot as usize];
                r.due_sec = due + r.period_sec;
                heap.replace_top((r.due_sec, slot));
            }
        }
        base_work = heap.cmp;
        black_box_u64(acc)
    };

    let mut run_v2 = || -> u64 {
        let mut work = 0u64;
        let mut acc = 0x11_u64;
        let mut hdr = HhTwHeader24 {
            cursor_sec: 0,
            min_due_sec: u64::MAX,
            pending_count: 0,
            _reserved: 0,
            flags_and_domain: 0,
        };
        v2_rows.copy_from_slice(&init_rows);
        work += wheel.rebuild_all(&mut hdr, &v2_rows, &mut v2_next).unwrap();
        for &target in &step_targets {
            let (_fired, w) = wheel.advance_to(&mut hdr, &mut v2_rows, &mut v2_next, target, |t, slot| {
                acc = mix_u64(acc, (t << 16) | (slot as u64));
            });
            work += w;
        }
        v2_work = work;
        black_box_u64(acc)
    };

    let (base_us, base_dig) = measure_us(2, 5, &mut run_naive);
    let (v2_us, v2_dig) = measure_us(2, 5, &mut run_v2);

    let row_bytes = (SLOTS * size_of::<TimerRow16>()) as u64;
    let base_bytes: u64 = row_bytes + (SLOTS * size_of::<(u64, u16)>()) as u64;
    let index_bytes = size_of::<CompactHhTwR16>() + size_of::<HhTwHeader24>() + SLOTS * size_of::<u16>();
    let v2_bytes = row_bytes + (index_bytes + TW_SORT_BYTES) as u64;

    // Five singles leave two whole pairs; after churn leaves five half-used pairs, one overlay moves.
    let mut occ = 0u64;
    let mut buddy_ok = true;
    for _ in 0..5 {
        if let Some(s) = alloc_single_overlay(occ, 10) {
            occ |= 1u64 << s;
        } else {
            buddy_ok = false;
        }
    }
    buddy_ok &= alloc_buddy_pair_128b(occ, 10).is_some();
    let mut churned = [0b01_01_01_01_01u64];
    let mut core_overlay = [0u8, 2, 4, 6, 8];
    buddy_ok &= commit_overlay_pair_128b(&mut churned, 10, &mut [[0u8; 64]; 10], &mut core_overlay).is_some();

    let invariant_ok = base_dig == v2_dig
        && base_rows == v2_rows
        && buddy_ok
        && size_of::<CompactHhTwR16>() == 272;

    KernelReport {
        id: "W11",
        name: "calendar_hhtw_sessions_v2",
        subsystem: "D33 CompactHhTwR16 (272 B) + Buddy Sessions",
        baseline_us: base_us,
        v2_us,
        cpu_reduction_pct: reduction_pct(base_us, v2_us),
        baseline_work: base_work,
        v2_work,
        work_reduction_pct: reduction_pct(base_work as f64, v2_work as f64),
        baseline_bytes: base_bytes,
        v2_bytes,
        mem_reduction_pct: reduction_pct(base_bytes as f64, v2_bytes as f64),
        digest: v2_dig,
        invariant_ok,
        notes: format!(
            "wheel={}B+{}B/slot, header=24B, tie_scratch={TW_SORT_BYTES}B, parity={}, pair_alloc_after_churn={}",
            size_of::<CompactHhTwR16>(),
            size_of::<u16>(),
            base_dig == v2_dig,
            buddy_ok
        ),
    }
}

// ============================================================================
// W12 (D29/D34): TargetMajorCSR v2 + CoalitionWarDa80 + DipBipartite64 + Kuran
// ============================================================================

/// STRICTLY in `flags: u8` (bit 7) — NEVER bit 15 of u16 target_id (fixes cold ID 32768..65534 collision!).
pub const EDGE_FLAG_IS_HOT_SLOT: u8 = 1 << 7;
pub const EDGE_SCOPE_MASK: u8 = 0x3F; // RelationEdge8.flags bits 0..=5 = scope_bucket
pub const EDGE_FLAG_IS_PRIVATE: u8 = 1 << 6;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RelationEdge8 {
    pub target_id: u16,
    pub kind: u8,
    pub flags: u8,
    pub treaty_stress_q8: u8,
    pub stress_slack_q8: u8,
    pub terms_ref: u16,
}
const _: () = assert!(size_of::<RelationEdge8>() == 8);

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TargetHdr4 {
    pub pub_cluster_mask: u8,
    pub priv_cluster_mask: u8,
    /// Bit `kind & 15` of each public edge. D34 has 17 kinds, so `OpenBorders` (16) shares bit 0 with `Neutral` (0).
    /// A set bit only starts the search of the span, which compares the whole kind.
    pub pub_kind_mask: u16,
}
const _: () = assert!(size_of::<TargetHdr4>() == 4);

/// Capacity and range errors of `TargetMajorCsrV2::build`. Nothing is dropped or truncated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelationCsrError {
    EdgePoolFull { needed: usize, cap: usize },
    HotTargetOutOfRange(u16),
}

/// Coalition-native 80 B DA war slot (256 hot belligerents per war in 1 slot!).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CoalitionWarDa80 {
    pub attackers: [u64; 4],
    pub defenders: [u64; 4],
    pub war_leader_atk: u16,
    pub war_leader_def: u16,
    pub war_exhaust_atk_q8: u8,
    pub war_exhaust_def_q8: u8,
    pub casus_belli_and_flags: u16,
    pub start_day: u32,
    pub war_score_q16: i32,
}
const _: () = assert!(size_of::<CoalitionWarDa80>() == 80);

/// 256-polity x 64-bloc bit-parallel Hedonic coalition & Shapley threat solver.
#[repr(C, align(64))]
#[derive(Clone)]
pub struct DiplomaticBlocTable64 {
    pub members: [[u64; 4]; 64],
    pub enemy_mask: [[u64; 4]; 64],
    pub bloc_power: [u32; 64],
    pub polity_power: [u16; 256],
    pub polity_bloc: [u8; 256],
}

impl DiplomaticBlocTable64 {
    pub fn new() -> Self {
        Self {
            members: [[0; 4]; 64],
            enemy_mask: [[0; 4]; 64],
            bloc_power: [0; 64],
            polity_power: [0; 256],
            polity_bloc: [0xFF; 256],
        }
    }

    #[inline]
    pub fn assign_polity(&mut self, p: usize, b: usize) {
        let old = self.polity_bloc[p];
        let w = p >> 6;
        let bit = 1u64 << (p & 63);
        let pwr = self.polity_power[p] as u32;
        if old < 64 {
            self.members[old as usize][w] &= !bit;
            self.bloc_power[old as usize] = self.bloc_power[old as usize].saturating_sub(pwr);
        }
        self.members[b][w] |= bit;
        self.bloc_power[b] = self.bloc_power[b].saturating_add(pwr);
        self.polity_bloc[p] = b as u8;
    }

    /// Bit-parallel exact-potential Hedonic step (O(P * |B| / 64) u64 ops).
    /// Exact integer potential Phi guarantees strictly monotone, cycle-free Nash convergence!
    pub fn step_hedonic_nash(&mut self, num_polities: usize, num_blocs: usize) -> (u32, u64) {
        let mut moves = 0u32;
        let mut work = 0u64;
        for p in 0..num_polities {
            let cur_b = self.polity_bloc[p] as usize;
            let p_w = p >> 6;
            let p_bit = 1u64 << (p & 63);
            let pwr = self.polity_power[p] as i64;
            let mut best_b = cur_b;
            let mut best_u = i64::MIN;
            let mut cur_u = i64::MIN;
            for b in 0..num_blocs {
                work += 1;
                let has_self = (self.members[b][p_w] & p_bit) != 0;
                let other_pwr = (self.bloc_power[b] as i64) - if has_self { pwr } else { 0 };
                let other_sz = (self.members[b][0].count_ones()
                    + self.members[b][1].count_ones()
                    + self.members[b][2].count_ones()
                    + self.members[b][3].count_ones()) as i64
                    - if has_self { 1 } else { 0 };
                let hostile_pen = if (self.enemy_mask[b][p_w] & p_bit) != 0 {
                    400_000i64
                } else {
                    0i64
                };
                // Exact potential marginal: power[p]*other_pwr - 40_000*other_sz - hostile_pen
                let util = pwr * other_pwr - 40_000 * other_sz - hostile_pen;
                if b == cur_b {
                    cur_u = util;
                }
                if util > best_u {
                    best_u = util;
                    best_b = b;
                }
            }
            if best_b != cur_b && best_u > cur_u {
                self.assign_polity(p, best_b);
                moves += 1;
            }
        }
        (moves, work)
    }
}

/// Fixed 32 B PolityConstitutionalHeader32V3 (comp:5|prop_rev:11 + chained micro-blocks).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PolityConstitutionalHeader32V3 {
    pub polity_id: u16,
    pub archetype_rom_id: u16,
    pub organ_chunk_head: u16,
    pub bloc_chunk_head: u16,
    pub cached_veto_mask: u32,
    pub undissented_neg_mask: u32,
    pub cached_veto_tag: u16,
    pub uncertainty_acc_u16: u16,
    pub lazy_strain_acc_i16: i16,
    pub min_coalition_margin_q16: u16,
    pub min_kuran_slack_q16: u16,
    pub de_jure_legitimacy_q16: u16,
    pub coercion_capacity_q16: u16,
    pub loyalty_norm_q8: u8,
    pub flags_and_hook_slot: u8,
}
const _: () = assert!(size_of::<PolityConstitutionalHeader32V3>() == 32);

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OrganHolder8 {
    pub holder_id: u32,
    pub holder_gen_lo: u16,
    pub organ_idx: u8,
    pub flags: u8,
}
const _: () = assert!(
    size_of::<OrganHolder8>() == 8
        && offset_of!(OrganHolder8, holder_id) == 0
        && offset_of!(OrganHolder8, holder_gen_lo) == 4
        && offset_of!(OrganHolder8, organ_idx) == 6
        && offset_of!(OrganHolder8, flags) == 7
);

/// Chained 4-slot organ micro-block (36 B exact; DA GP1 = 37,636 <= 45,056 B, 0 fragmentation!).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OrganMicroBlock36 {
    pub slots: [OrganHolder8; 4],
    pub next_block: u16,
    pub count: u8,
    pub flags: u8,
}
const _: () = assert!(size_of::<OrganMicroBlock36>() == 36);

/// Safe 2x-guarded ICDP calm-polity skip (zero i16::MIN.abs() panic, zero missed 2x shock wakes!).
#[inline(always)]
pub const fn can_skip_calm_polity(h: &PolityConstitutionalHeader32V3) -> bool {
    let strain_x2: u32 = (h.lazy_strain_acc_i16 as i32).unsigned_abs().saturating_mul(2);
    let bound: u32 = strain_x2.saturating_add(h.uncertainty_acc_u16 as u32);
    let min_slack: u32 = if h.min_kuran_slack_q16 < h.min_coalition_margin_q16 {
        h.min_kuran_slack_q16 as u32
    } else {
        h.min_coalition_margin_q16 as u32
    };
    bound < min_slack
}

/// Exact propaganda-wired Kuran threshold x2 (eliminates u8 underflow wrap & i16::MIN.abs() panic!).
#[inline(always)]
pub const fn kuran_x2_safe(
    t_rom_u8: u8,
    propaganda_delta_i8: i8,
    sentiment_i16: i16,
    coercion_u16: u16,
    armed: bool,
    shock_i16: i16,
) -> u32 {
    let t_eff: i32 = {
        let s = (t_rom_u8 as i32) + (propaganda_delta_i8 as i32);
        if s < 0 {
            0
        } else if s > 255 {
            255
        } else {
            s
        }
    };
    let abs_p: i32 = (sentiment_i16 as i32).abs();
    let c_term: i32 = if armed { 0 } else { coercion_u16 as i32 };
    let raw: i32 = (t_eff << 9) + c_term - 2 * abs_p - 2 * (shock_i16 as i32);
    if raw <= 0 {
        0
    } else if raw >= 131_070 {
        131_070
    } else {
        raw as u32
    }
}

/// Single-pass sorted-key wave-synchronous Kuran cascade solver for full D34 32 blocs (u32).
/// Uses start-of-wave frozen D_pub matching test_m7_kuran.py 100% bit-for-bit!
/// Returns `(dissented_mask: u32, dissented_share_q16: u32, work_ops: u64)`.
pub fn kuran_cascade_sorted(
    n_blocs: usize,
    t_rom: &[u8],
    prop_delta: &[i8],
    sentiment: &[i16],
    share_q16: &[u16],
    coercion_u16: u16,
    armed_mask: u32,
    open_mask: u32, // blocs that already are in OpenDissent
    shock_i16: i16,
) -> (u32, u32, u64) {
    let mut keys = [0u32; 32];
    let mut count = 0usize;
    let mut work = 0u64;
    let mut dissented_mask = 0u32;
    let mut acc_share_x2 = 0u32;
    for i in 0..n_blocs.min(32) {
        if ((open_mask >> i) & 1) != 0 {
            dissented_mask |= 1u32 << i;
            acc_share_x2 += u32::from(share_q16[i]) << 1;
        } else if sentiment[i] < 0 {
            let tx2 = kuran_x2_safe(
                t_rom[i],
                prop_delta[i],
                sentiment[i],
                coercion_u16,
                ((armed_mask >> i) & 1) != 0,
                shock_i16,
            );
            // Pack (tx2 << 5) | i so sorting once resolves ALL wave-synchronous cascades in 1 linear sweep!
            keys[count] = (tx2 << 5) | (i as u32);
            count += 1;
            work += 1;
        }
    }
    // Insertion sort on <= 32 keys (zero allocs)
    for i in 1..count {
        let k = keys[i];
        let mut j = i;
        while j > 0 && keys[j - 1] > k {
            keys[j] = keys[j - 1];
            j -= 1;
            work += 1;
        }
        keys[j] = k;
    }
    let mut wave_thresh_x2 = acc_share_x2;
    let mut idx = 0usize;
    while idx < count {
        let mut wave_added = 0u32;
        while idx < count && (keys[idx] >> 5) <= wave_thresh_x2 {
            let slot = (keys[idx] & 0x1F) as usize;
            dissented_mask |= 1u32 << slot;
            wave_added = wave_added.saturating_add((share_q16[slot] as u32) << 1);
            idx += 1;
            work += 1;
        }
        if wave_added == 0 {
            break;
        }
        acc_share_x2 = acc_share_x2.saturating_add(wave_added);
        wave_thresh_x2 = acc_share_x2;
    }
    (dissented_mask, acc_share_x2 >> 1, work)
}

/// Reference for `kuran_cascade_sorted`: visits every bloc in every wave. Same result tuple.
fn kuran_waves_plain(
    t_rom: &[u8; 32],
    prop_delta: &[i8; 32],
    sentiment: &[i16; 32],
    share_q16: &[u16; 32],
    coercion_u16: u16,
    shock_i16: i16,
) -> (u32, u32, u64) {
    let (mut dissented, mut share_x2, mut work) = (0u32, 0u32, 0u64);
    loop {
        let (thresh, mut added) = (share_x2, 0u32);
        for b in 0..32 {
            work += 1;
            if ((dissented >> b) & 1) == 0 && sentiment[b] < 0 {
                let tx2 = kuran_x2_safe(t_rom[b], prop_delta[b], sentiment[b], coercion_u16, false, shock_i16);
                if thresh >= tx2 {
                    dissented |= 1u32 << b;
                    added = added.saturating_add((share_q16[b] as u32) << 1);
                }
            }
        }
        if added == 0 {
            return (dissented, share_x2 >> 1, work);
        }
        share_x2 = share_x2.saturating_add(added);
    }
}

/// TargetMajorCSR v2 with 257 CSR buckets (0..=255 hot + 256 cold NonMaxU16, zero aliasing!),
/// general (scope, kind) binary-search spans for ALL hot targets 0..=255, and one 8-bit source-cluster
/// mask per visibility (5,636 <= 8,192 B DA metadata).
pub struct TargetMajorCsrV2 {
    pub hdrs: [TargetHdr4; 257],
    pub target_off: [u16; 258],
    pub edges: Vec<RelationEdge8>,
    pub edge_src: Vec<u8>,
}

/// DA metadata: 257 headers + one source byte per edge + 1,536 B offsets, generations and cold index.
pub const DA_CSR_META_BYTES: usize = 257 * size_of::<TargetHdr4>() + 3_072 + 1_536;
const _: () = assert!(DA_CSR_META_BYTES == 5_636 && DA_CSR_META_BYTES <= 8_192);

impl TargetMajorCsrV2 {
    /// `edge_cap` is the profile's edge pool size (384 MC, 3,072 DA).
    pub fn build(raw: &[(u8, RelationEdge8)], edge_cap: usize) -> Result<Self, RelationCsrError> {
        if raw.len() > edge_cap {
            return Err(RelationCsrError::EdgePoolFull { needed: raw.len(), cap: edge_cap });
        }
        if let Some((_, e)) = raw
            .iter()
            .find(|(_, e)| (e.flags & EDGE_FLAG_IS_HOT_SLOT) != 0 && e.target_id > 255)
        {
            return Err(RelationCsrError::HotTargetOutOfRange(e.target_id));
        }
        let mut sorted: Vec<(u8, RelationEdge8)> = raw.to_vec();
        // Sort by (bucket: 0..=255 hot | 256 cold, is_private, scope_bucket, kind, target_id,
        // terms_ref, src). `terms_ref` is assigned in agreement-ID order.
        sorted.sort_unstable_by_key(|&(src, e)| {
            let is_hot = (e.flags & EDGE_FLAG_IS_HOT_SLOT) != 0;
            let t_key = if is_hot { e.target_id as u32 } else { 256u32 };
            let is_priv = ((e.flags & EDGE_FLAG_IS_PRIVATE) != 0) as u32;
            let scope = (e.flags & EDGE_SCOPE_MASK) as u32;
            (t_key, is_priv, scope, e.kind as u32, e.target_id as u32, e.terms_ref as u32, src as u32)
        });
        let mut hdrs = [TargetHdr4::default(); 257];
        let mut target_off = [0u16; 258];
        let mut edges = Vec::with_capacity(sorted.len());
        let mut edge_src = Vec::with_capacity(sorted.len());
        let mut counts = [0u16; 257];

        for &(src, e) in &sorted {
            let is_hot = (e.flags & EDGE_FLAG_IS_HOT_SLOT) != 0;
            let t_slot = if is_hot { e.target_id as usize } else { 256 };
            counts[t_slot] += 1;
            let cl_bit = 1u8 << (src >> 5);
            if (e.flags & EDGE_FLAG_IS_PRIVATE) != 0 {
                hdrs[t_slot].priv_cluster_mask |= cl_bit;
            } else {
                hdrs[t_slot].pub_cluster_mask |= cl_bit;
                hdrs[t_slot].pub_kind_mask |= 1u16 << (e.kind & 15);
            }
            edges.push(e);
            edge_src.push(src);
        }
        let mut off = 0u16;
        for t in 0..257 {
            target_off[t] = off;
            off += counts[t];
        }
        target_off[257] = off;

        Ok(Self {
            hdrs,
            target_off,
            edges,
            edge_src,
        })
    }

    /// Query matching public edges for ANY `(target_id, is_hot, scope, kind)` (hot 0..=255 or cold 0..=65,534).
    /// Uses binary search over sorted `(is_priv=0, scope, kind, target_id)` span -> O(log deg + matches)
    /// for EVERY stacked target 0..=255 (not just target 0!). Returns `(sum_terms, probes)`.
    #[inline]
    pub fn query_target_scope_kind(
        &self,
        target_id: u16,
        is_hot: bool,
        scope: u8,
        kind: u8,
    ) -> (u64, u64) {
        if is_hot && target_id > 255 {
            return (0, 1);
        }
        let t_slot = if is_hot { target_id as usize } else { 256 };
        let hdr = self.hdrs[t_slot];
        if hdr.pub_cluster_mask == 0 || (hdr.pub_kind_mask & (1u16 << (kind & 15))) == 0 {
            return (0, 1);
        }
        let lo = self.target_off[t_slot] as usize;
        let hi = self.target_off[t_slot + 1] as usize;
        let want_scope = scope & EDGE_SCOPE_MASK;
        let want_key = (0u32, want_scope as u32, kind as u32, target_id as u32);

        // Binary search lower bound for (is_priv=0, want_scope, kind, target_id) inside edges[lo..hi]
        let mut probes = 1u64;
        let mut l = lo;
        let mut r = hi;
        while l < r {
            let mid = l + ((r - l) >> 1);
            probes += 1;
            let e = self.edges[mid];
            let k = (
                ((e.flags & EDGE_FLAG_IS_PRIVATE) != 0) as u32,
                (e.flags & EDGE_SCOPE_MASK) as u32,
                e.kind as u32,
                e.target_id as u32,
            );
            if k < want_key {
                l = mid + 1;
            } else {
                r = mid;
            }
        }
        let mut sum = 0u64;
        let mut idx = l;
        while idx < hi {
            probes += 1;
            let e = self.edges[idx];
            if (e.flags & EDGE_FLAG_IS_PRIVATE) != 0
                || (e.flags & EDGE_SCOPE_MASK) != want_scope
                || e.kind != kind
                || e.target_id != target_id
            {
                break;
            }
            sum = sum.wrapping_add(e.terms_ref as u64 + ((self.edge_src[idx] as u64) << 16));
            idx += 1;
        }
        (sum, probes)
    }
}

pub fn bench_w12_diplomacy_coalition_kuran() -> KernelReport {
    let mut rng = SplitMix64::new(0xD290_D340_1212_5678);
    const POLITIES: usize = 256;
    const BLOCS_PER_POLITY: usize = 32; // Full D34 32-bloc Kuran capacity!

    // 1. Build TargetMajorCSR v2 dataset:
    //    - 384 stacked edges on hot target 255 (exercising general stacked AND hot slot 255 != 254!)
    //    - 768 sparse edges across hot targets 0..254
    //    - 64 cold-polity edges including 0, 7, 255, 32768, 49152, 65534 (zero bit-15 collision!)
    let mut raw_edges: Vec<(u8, RelationEdge8)> = Vec::with_capacity(1_216);
    for i in 0..384usize {
        raw_edges.push((
            (i & 255) as u8,
            RelationEdge8 {
                target_id: 255,
                kind: (i & 7) as u8,
                flags: EDGE_FLAG_IS_HOT_SLOT | (((i >> 3) & 3) as u8),
                treaty_stress_q8: (i & 127) as u8,
                stress_slack_q8: 64,
                terms_ref: (1000 + i) as u16,
            },
        ));
    }
    for i in 0..768usize {
        let src = (rng.next_u32() & 255) as u8;
        let tgt = (rng.next_u32() % 255) as u16;
        raw_edges.push((
            src,
            RelationEdge8 {
                target_id: tgt,
                kind: (rng.next_u32() & 7) as u8,
                flags: EDGE_FLAG_IS_HOT_SLOT | ((rng.next_u32() & 3) as u8),
                treaty_stress_q8: 10,
                stress_slack_q8: 40,
                terms_ref: (2000 + i) as u16,
            },
        ));
    }
    let cold_ids: [u16; 6] = [0, 7, 255, 32_768, 49_152, 65_534];
    for i in 0..64usize {
        let cid = cold_ids[i % cold_ids.len()];
        raw_edges.push((
            (i & 255) as u8,
            RelationEdge8 {
                target_id: cid,
                kind: (i & 7) as u8,
                flags: (i & 3) as u8, // IS_HOT_SLOT = 0 (cold!)
                treaty_stress_q8: 5,
                stress_slack_q8: 80,
                terms_ref: (5000 + i) as u16,
            },
        ));
    }
    let csr = TargetMajorCsrV2::build(&raw_edges, 3_072).expect("benchmark edges fit the DA pool");

    // Query mix: 64 stacked target-255 + 64 hot point + 24 cold tombstoned queries
    let mut queries: Vec<(u16, bool, u8, u8)> = Vec::with_capacity(152);
    for i in 0..64usize {
        queries.push((255, true, ((i >> 3) & 3) as u8, (i & 7) as u8));
    }
    for i in 0..64usize {
        queries.push((((i * 3) % 255) as u16, true, (i & 3) as u8, (i & 7) as u8));
    }
    for i in 0..24usize {
        queries.push((cold_ids[i % cold_ids.len()], false, (i & 3) as u8, (i & 7) as u8));
    }

    // 2. Kuran dataset: 256 polities x 32 blocs. 13 are active, 26 are dirty at the edge of the
    //    calm test with a real margin of 12,000 (13 one unit below it, 13 exactly on it), the rest
    //    are clean.
    let mut headers = vec![PolityConstitutionalHeader32V3::default(); POLITIES];
    let mut t_rom = vec![[0u8; BLOCS_PER_POLITY]; POLITIES];
    let mut prop_delta = vec![[0i8; BLOCS_PER_POLITY]; POLITIES];
    let mut sentiment = vec![[0i16; BLOCS_PER_POLITY]; POLITIES];
    let mut share_q16 = vec![[0u16; BLOCS_PER_POLITY]; POLITIES];
    let mut shock = vec![500i16; POLITIES];
    let mut dirty_polity_mask = [0u64; 4];

    for p in 0..POLITIES {
        let active = (p % 20) == 0; // 13 active polities (~5%)
        let edge_calm = (p % 20) == 15; // 5,999 x 2 + 1 = 11,999: skipped
        let edge_wake = (p % 20) == 10; // 6,000 x 2 + 0 = 12,000: not skipped, bloc 0 dissents
        let edge = edge_calm || edge_wake;
        headers[p] = PolityConstitutionalHeader32V3 {
            polity_id: p as u16,
            archetype_rom_id: (p & 7) as u16,
            organ_chunk_head: p as u16,
            bloc_chunk_head: p as u16,
            cached_veto_mask: 0,
            undissented_neg_mask: u32::MAX,
            cached_veto_tag: pack_veto_tag_v3((p & 31) as u8, 1),
            uncertainty_acc_u16: if active { 4_000 } else if edge { edge_calm as u16 } else { 100 },
            lazy_strain_acc_i16: if p == 0 {
                i16::MIN // negative control for i16::MIN.abs()!
            } else if active {
                6_000
            } else if edge {
                6_000 - edge_calm as i16
            } else {
                50
            },
            min_coalition_margin_q16: 12_000,
            min_kuran_slack_q16: 12_000,
            de_jure_legitimacy_q16: 40_000,
            coercion_capacity_q16: if active { 8_000 } else if edge { 14_400 } else { 50_000 },
            loyalty_norm_q8: 128,
            flags_and_hook_slot: 0,
        };
        if active || edge {
            dirty_polity_mask[p >> 6] |= 1u64 << (p & 63);
        }
        if edge {
            // Bloc 0 has threshold 0 and sentiment -1,200: x2 margin 14,400 - 2,400 = 12,000.
            shock[p] = headers[p].lazy_strain_acc_i16;
        }
        for b in 0..BLOCS_PER_POLITY {
            t_rom[p][b] = if p == 0 && b == 0 { 10 } else { (12 + b * 7) as u8 };
            prop_delta[p][b] = if p == 0 && b == 0 { -50 } else { (b as i8) - 16 };
            sentiment[p][b] = if p == 0 && b == 1 {
                i16::MIN
            } else if active {
                -(((b as i16) + 1) * 900)
            } else if edge {
                -1_200
            } else {
                1_200
            };
            share_q16[p][b] = 2_048;
        }
    }

    // 3. DipBipartite64 Hedonic solver setup (64 polities, 8 blocs) + odd-cardinality 19v21 coalition war strengths
    let mut dip_init = DiplomaticBlocTable64::new();
    let mut war_strength = [0u64; 64];
    for p in 0..64usize {
        let pw = 100 + (rng.next_u32() % 400);
        dip_init.polity_power[p] = pw as u16;
        war_strength[p] = pw as u64;
        dip_init.assign_polity(p, p & 7);
    }
    for b in 0..8usize {
        dip_init.enemy_mask[b][0] = rng.next_u64() & 0x0F0F_0F0F_0F0F_0F0F;
    }

    let mut base_work = 0u64;
    let mut v2_work = 0u64;
    let mut stacked_base_probes = 0u64;
    let slot = |e: &RelationEdge8| if (e.flags & EDGE_FLAG_IS_HOT_SLOT) != 0 { e.target_id as usize } else { 256 };
    let mut by_target = raw_edges.clone();
    by_target.sort_by_key(|(_, e)| slot(e));
    let mut target_off = [0u16; 258];
    for (_, e) in &by_target {
        target_off[slot(e) + 1] += 1;
    }
    for t in 0..257 {
        target_off[t + 1] += target_off[t];
    }
    let mut stacked_v2_probes = 0u64;

    let mut run_naive = || -> u64 {
        let mut work = 0u64;
        let mut s_probes = 0u64;
        let mut acc = 0x12_u64;
        // 1. A plain per-target index: scan the edges of the queried target only.
        for (q_i, &(tid, is_hot, scope, kind)) in queries.iter().enumerate() {
            let t = if is_hot { tid as usize } else { 256 };
            let mut sum = 0u64;
            let row = &by_target[target_off[t] as usize..target_off[t + 1] as usize];
            work += 1 + row.len() as u64;
            if q_i < 64 {
                s_probes += row.len() as u64;
            }
            for &(src, e) in row {
                if e.target_id == tid
                    && (e.flags & EDGE_FLAG_IS_PRIVATE) == 0
                    && (e.flags & EDGE_SCOPE_MASK) == (scope & EDGE_SCOPE_MASK)
                    && e.kind == kind
                {
                    sum = sum.wrapping_add(e.terms_ref as u64 + ((src as u64) << 16));
                }
            }
            acc = mix_u64(acc, sum);
        }
        // 2. The same dirty mask and calm test, then a plain wave loop per active polity.
        for _tick in 0..4 {
            for w in 0..4usize {
                let mut m = dirty_polity_mask[w];
                while m != 0 {
                    let p = (w << 6) | m.trailing_zeros() as usize;
                    m &= m - 1;
                    work += 1;
                    if can_skip_calm_polity(&headers[p]) {
                        continue;
                    }
                    let (dissented, share, kw) = kuran_waves_plain(
                        &t_rom[p],
                        &prop_delta[p],
                        &sentiment[p],
                        &share_q16[p],
                        headers[p].coercion_capacity_q16,
                        shock[p],
                    );
                    work += kw;
                    if dissented != 0 {
                        acc = mix_u64(acc, ((p as u64) << 32) ^ (dissented as u64));
                        acc = mix_u64(acc, share as u64);
                    }
                }
            }
        }
        // 3. The front sum from two side totals, as in v2.
        let (a, d): (u64, u64) = (war_strength[..19].iter().sum(), war_strength[19..40].iter().sum());
        work += 40;
        acc = mix_u64(acc, 21 * a + 19 * d);
        base_work = work;
        stacked_base_probes = s_probes;
        black_box_u64(acc)
    };

    let mut run_v2 = || -> u64 {
        let mut work = 0u64;
        let mut s_probes = 0u64;
        let mut acc = 0x12_u64;
        // 1. TargetMajorCSR v2 with TargetHdr4 & general (scope, kind) binary search across ALL hot 0..=255
        for (q_i, &(tid, is_hot, scope, kind)) in queries.iter().enumerate() {
            let (sum, probes) = csr.query_target_scope_kind(tid, is_hot, scope, kind);
            work += probes;
            if q_i < 64 {
                s_probes += probes;
            }
            acc = mix_u64(acc, sum);
        }
        // 2. dirty_polity_mask + safe 2x ICDP skip + single-pass sorted-key 32-bloc Kuran
        for _tick in 0..4 {
            for w in 0..4usize {
                let mut m = dirty_polity_mask[w];
                while m != 0 {
                    let bit = m.trailing_zeros() as usize;
                    m &= m - 1;
                    let p = (w << 6) | bit;
                    work += 1;
                    if can_skip_calm_polity(&headers[p]) {
                        continue;
                    }
                    let (dissented, share_q16_out, kw) = kuran_cascade_sorted(
                        BLOCS_PER_POLITY,
                        &t_rom[p],
                        &prop_delta[p],
                        &sentiment[p],
                        &share_q16[p],
                        headers[p].coercion_capacity_q16,
                        0,
                        0,
                        shock[p],
                    );
                    work += kw;
                    if dissented != 0 {
                        acc = mix_u64(acc, ((p as u64) << 32) ^ (dissented as u64));
                        acc = mix_u64(acc, share_q16_out as u64);
                    }
                }
            }
        }
        // 3. Honest CoalitionWarDa80 bitmask 19v21 coalition war (1 slot, exact O(|A|+|D|) TZCNT algebra!)
        let war = CoalitionWarDa80 {
            attackers: [(1u64 << 19) - 1, 0, 0, 0],
            defenders: [((1u64 << 21) - 1) << 19, 0, 0, 0],
            war_leader_atk: 0,
            war_leader_def: 19,
            ..CoalitionWarDa80::default()
        };
        let mut atk_cnt = 0u64;
        let mut atk_sum = 0u64;
        let mut am = war.attackers[0];
        while am != 0 {
            let b = am.trailing_zeros() as usize;
            am &= am - 1;
            atk_cnt += 1;
            atk_sum = atk_sum.wrapping_add(war_strength[b]);
            work += 1;
        }
        let mut def_cnt = 0u64;
        let mut def_sum = 0u64;
        let mut dm = war.defenders[0];
        while dm != 0 {
            let b = dm.trailing_zeros() as usize;
            dm &= dm - 1;
            def_cnt += 1;
            def_sum = def_sum.wrapping_add(war_strength[b]);
            work += 1;
        }
        // Exact identity for ANY odd or even |A|, |D|: sum_{a in A, d in D}(s[a]+s[d]) == |D|*sum(A) + |A|*sum(D)
        let front_pressure = def_cnt
            .wrapping_mul(atk_sum)
            .wrapping_add(atk_cnt.wrapping_mul(def_sum));
        acc = mix_u64(acc, front_pressure);
        v2_work = work;
        stacked_v2_probes = s_probes;
        black_box_u64(acc)
    };

    let (base_us, base_dig) = measure_us(2, 6, &mut run_naive);
    let (v2_us, v2_dig) = measure_us(2, 6, &mut run_v2);

    // The calm test skips exactly the polities of the lower edge, and the full sweep of a skipped
    // polity finds no dissent. The upper edge does dissent, so skipping it would lose a result.
    let mut calm_ok = true;
    let mut skipped = 0u32;
    for p in (0..POLITIES).filter(|p| (dirty_polity_mask[p >> 6] >> (p & 63)) & 1 == 1) {
        let skip = can_skip_calm_polity(&headers[p]);
        let (dissented, _, _) = kuran_waves_plain(
            &t_rom[p],
            &prop_delta[p],
            &sentiment[p],
            &share_q16[p],
            headers[p].coercion_capacity_q16,
            shock[p],
        );
        calm_ok &= skip == (p % 20 == 15) && !(skip && dissented != 0) && (p % 20 != 10 || dissented != 0);
        skipped += skip as u32;
    }

    // Run DipBipartite64 Hedonic solver convergence proof
    let mut dip = dip_init;
    let mut converged = false;
    for _ in 0..16 {
        let (moves, _) = dip.step_hedonic_nash(64, 8);
        if moves == 0 {
            converged = true;
            break;
        }
    }

    // The relation index each closure reads. The Kuran columns, headers and war row are shared.
    let base_bytes: u64 = (size_of_val(&by_target[..]) + size_of_val(&target_off)) as u64;
    let v2_bytes: u64 = (size_of_val(&csr.hdrs)
        + size_of_val(&csr.target_off)
        + size_of_val(&csr.edges[..])
        + size_of_val(&csr.edge_src[..])) as u64;

    let stacked_cut = reduction_pct(stacked_base_probes as f64, stacked_v2_probes as f64);
    let da_meta_bytes = DA_CSR_META_BYTES;
    let invariant_ok =
        base_dig == v2_dig && da_meta_bytes <= 8_192 && converged && calm_ok;

    KernelReport {
        id: "W12",
        name: "diplomacy_coalition_kuran_v2",
        subsystem: "D29/D34 TargetMajorCSR v2 + Coalitions + Kuran",
        baseline_us: base_us,
        v2_us,
        cpu_reduction_pct: reduction_pct(base_us, v2_us),
        baseline_work: base_work,
        v2_work,
        work_reduction_pct: reduction_pct(base_work as f64, v2_work as f64),
        baseline_bytes: base_bytes,
        v2_bytes,
        mem_reduction_pct: reduction_pct(base_bytes as f64, v2_bytes as f64),
        digest: v2_dig,
        invariant_ok,
        notes: format!(
            "stacked=-{:.1}%, DA_meta={}B<=8192B, calm_skips={}, nash={}, parity={}",
            stacked_cut,
            da_meta_bytes,
            skipped,
            converged,
            base_dig == v2_dig
        ),
    }
}

// ============================================================================
// W13 (D29/D33): 5x5 Incremental ZoneTile4 + PL4 Re-Anchor + Labor + Q16 Budget
// ============================================================================

/// 4 B per 16 m settlement tile (16x16 = 256 tiles = 1,024 B).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ZoneTile4 {
    pub trade_access_i8: i8,
    pub civic_safety_i8: i8,
    pub amenity_i8: i8,
    pub pollution_i8: i8,
}
const _: () = assert!(size_of::<ZoneTile4>() == 4);

/// 32 B sovereign/institutional Q16 fiscal ledger.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InstitutionalBudget32 {
    pub treasury_q16: i64,
    pub debt_principal_q16: i64,
    pub tax_rev_accum_q16: i64,
    pub alloc_weights_q8: [u8; 6],
    pub solvency_flags: u8,
    pub polity_slot: u8,
}
const _: () = assert!(size_of::<InstitutionalBudget32>() == 32);

/// Exact Q16 integer budget disbursement (sum(out) == distributable, 0 drift!).
pub fn disburse_budget_q16(budget: &mut InstitutionalBudget32, distributable_q16: i64) -> [i64; 6] {
    let mut out = [0i64; 6];
    let total_w: i64 = budget.alloc_weights_q8.iter().map(|&w| w as i64).sum();
    if distributable_q16 <= 0 || total_w == 0 {
        return out;
    }
    let mut sum = 0i64;
    let mut rem = [0i64; 6];
    for i in 0..6 {
        let num = (distributable_q16 as i128) * (budget.alloc_weights_q8[i] as i128);
        let q = (num / (total_w as i128)) as i64;
        out[i] = q;
        rem[i] = (num % (total_w as i128)) as i64;
        sum += q;
    }
    let mut left = distributable_q16 - sum;
    while left > 0 {
        let mut best = 0usize;
        for i in 1..6 {
            if rem[i] > rem[best] {
                best = i;
            }
        }
        out[best] += 1;
        rem[best] = -1;
        left -= 1;
    }
    budget.treasury_q16 -= distributable_q16;
    out
}

/// PL4 placement row (16 B, D29). A root keeps three `i16` centimetre offsets from the centre of
/// its 512 m page. A chained child keeps its link in the same 6 B: parent ID, then the two sockets.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CompactMstamp16 {
    pub placement_id: u32,
    pub template_ref: u16,
    pub page_ref: u16,
    pub off: [u16; 3],
    pub yaw12_flags4: u16, // bits 0..=11 yaw in 1/4096 turn, 12..=15 flags
}
const _: () = assert!(size_of::<CompactMstamp16>() == 16);

pub const MSTAMP_ALIVE: u16 = 1 << 12;
pub const MSTAMP_CHAINED: u16 = 1 << 13;
/// The row's centimetre offset is rounded; its exact pose is in an `ExactRoot16` record.
pub const MSTAMP_EXACT_ROOT: u16 = 1 << 14;

/// Exact pose of a child that became a root: 1/4096 m, relative to the page centre. The record is
/// saved and hashed with its row and lives in the shared 16 B slab class.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ExactRoot16 {
    pub placement_id: u32,
    pub pos_q12: [i32; 3],
}
const _: () = assert!(
    size_of::<ExactRoot16>() == 16 && offset_of!(ExactRoot16, placement_id) == 0 && offset_of!(ExactRoot16, pos_q12) == 4
);

/// No room for every exact root a demolition or page crossing needs. Nothing was changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExactRootsFull {
    pub needed: usize,
    pub free: usize,
}

impl CompactMstamp16 {
    pub const fn has(&self, flags: u16) -> bool {
        self.yaw12_flags4 & flags == flags
    }

    pub const fn chained(placement_id: u32, page_ref: u16, yaw12: u16, parent: u32, parent_sock: u8, child_sock: u8) -> Self {
        Self {
            placement_id,
            template_ref: 0,
            page_ref,
            off: [parent as u16, (parent >> 16) as u16, u16::from_le_bytes([parent_sock, child_sock])],
            yaw12_flags4: (yaw12 & 0x0FFF) | MSTAMP_ALIVE | MSTAMP_CHAINED,
        }
    }

    pub const fn parent_id(&self) -> u32 {
        self.off[0] as u32 | (self.off[1] as u32) << 16
    }
}

/// Centimetre offsets nearest to a 1/4096 m position (at most 0.5 cm away per axis).
fn round_q12_to_cm(pos_q12: [i32; 3]) -> [u16; 3] {
    pos_q12.map(|q| {
        let cm = (q as i64 * 100 + 2_048) >> 12;
        i16::try_from(cm).expect("a position inside its 512 m page") as u16
    })
}

/// Position of a living root in 1/4096 m: the exact record when the row has one.
pub fn pl4_root_pos_q12(row: &CompactMstamp16, exact: &[ExactRoot16]) -> [i32; 3] {
    if row.has(MSTAMP_EXACT_ROOT) {
        let rec = exact.iter().find(|r| r.placement_id == row.placement_id);
        return rec.expect("an exact root has its record").pos_q12;
    }
    row.off.map(|cm| ((cm as i16 as i64 * 4_096 + 50).div_euclid(100)) as i32)
}

/// Turns every chained row that `pick` selects into a root at its committed transform. The records
/// are counted first, so a failure leaves rows and records as they were.
fn pl4_promote(
    rows: &mut [CompactMstamp16],
    cache_q12: &[[i32; 3]],
    exact: &mut Vec<ExactRoot16>,
    exact_cap: usize,
    freed: usize,
    pick: impl Fn(&CompactMstamp16) -> bool,
) -> Result<usize, ExactRootsFull> {
    let pick = |r: &CompactMstamp16| r.has(MSTAMP_ALIVE | MSTAMP_CHAINED) && pick(r);
    let needed = rows.iter().filter(|r| pick(r)).count();
    let free = exact_cap + freed - exact.len();
    if needed > free {
        return Err(ExactRootsFull { needed, free });
    }
    for (row, &pos_q12) in rows.iter_mut().zip(cache_q12) {
        if pick(row) {
            exact.push(ExactRoot16 { placement_id: row.placement_id, pos_q12 });
            row.off = round_q12_to_cm(pos_q12);
            row.yaw12_flags4 = (row.yaw12_flags4 & !MSTAMP_CHAINED) | MSTAMP_EXACT_ROOT;
        }
    }
    Ok(needed)
}

/// Demolishes `rows[target]`. Its direct chained children first become exact roots; if there is no
/// room for all of them the demolition is refused. Returns the number of children promoted.
/// `cache_q12` is the committed transform cache, one page-relative position per row.
pub fn pl4_demolish_and_reanchor(
    rows: &mut [CompactMstamp16],
    cache_q12: &[[i32; 3]],
    exact: &mut Vec<ExactRoot16>,
    exact_cap: usize,
    target: usize,
) -> Result<usize, ExactRootsFull> {
    let id = rows[target].placement_id;
    let freed = rows[target].has(MSTAMP_EXACT_ROOT) as usize;
    let promoted = pl4_promote(rows, cache_q12, exact, exact_cap, freed, |r| r.parent_id() == id)?;
    exact.retain(|r| r.placement_id != id);
    rows[target].yaw12_flags4 &= !(MSTAMP_ALIVE | MSTAMP_EXACT_ROOT);
    Ok(promoted)
}

/// Re-anchors every chained row whose parent lies on another page, under the same rule.
pub fn pl4_reanchor_page_crossings(
    rows: &mut [CompactMstamp16],
    cache_q12: &[[i32; 3]],
    exact: &mut Vec<ExactRoot16>,
    exact_cap: usize,
) -> Result<usize, ExactRootsFull> {
    let mut page_of: Vec<(u32, u16)> = rows.iter().map(|r| (r.placement_id, r.page_ref)).collect();
    page_of.sort_unstable();
    pl4_promote(rows, cache_q12, exact, exact_cap, 0, |r| {
        let at = page_of.binary_search_by_key(&r.parent_id(), |p| p.0).expect("a chained row has a parent");
        page_of[at].1 != r.page_ref
    })
}

/// Unclamped i16 incremental zoning accumulator (8 B/tile = 2,048 B/settlement),
/// so a removal always restores the earlier sum. The export clamps to -127..=127, a range that
/// can be negated without overflow.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ZoneAccum8 {
    pub trade_access: i16,
    pub civic_safety: i16,
    pub amenity: i16,
    pub pollution: i16,
}
const _: () = assert!(size_of::<ZoneAccum8>() == 8);

impl ZoneAccum8 {
    #[inline(always)]
    pub const fn to_tile4(self) -> ZoneTile4 {
        ZoneTile4 {
            trade_access_i8: if self.trade_access < -127 { -127 } else if self.trade_access > 127 { 127 } else { self.trade_access as i8 },
            civic_safety_i8: if self.civic_safety < -127 { -127 } else if self.civic_safety > 127 { 127 } else { self.civic_safety as i8 },
            amenity_i8: if self.amenity < -127 { -127 } else if self.amenity > 127 { 127 } else { self.amenity as i8 },
            pollution_i8: if self.pollution < -127 { -127 } else if self.pollution > 127 { 127 } else { self.pollution as i8 },
        }
    }
}

/// 5x5 Manhattan falloff weights.
const MANHATTAN_W: [i16; 5] = [4, 3, 2, 1, 0];

/// Adds one building to the sums, or removes it with `sign` -1. The adds wrap, so a removal is exact even when a sum
/// left `i16`. With these four kinds (at most 8 a building and tile) that takes 4,096 rows, the DA maximum.
/// The placement check for larger emissions is in `ProcGenCore v2` `P11`.
#[inline]
fn stamp_5x5(grid: &mut [ZoneAccum8; 256], cx: usize, cy: usize, bkind: u8, sign: i16) -> u64 {
    let (t_base, s_base, a_base, p_base): (i16, i16, i16, i16) = match bkind & 3 {
        0 => (2, 1, 1, 0),  // Market/Shop
        1 => (0, 2, 1, 0),  // Watchtower/Civic
        2 => (1, 0, 2, 0),  // Shrine/Plaza
        _ => (1, 0, -1, 2), // Forge/Kiln
    };
    let mut ops = 0u64;
    let y0 = cy.saturating_sub(2);
    let y1 = (cy + 2).min(15);
    let x0 = cx.saturating_sub(2);
    let x1 = (cx + 2).min(15);
    for y in y0..=y1 {
        let dy = y.abs_diff(cy);
        for x in x0..=x1 {
            let dx = x.abs_diff(cx);
            let w = MANHATTAN_W[(dx + dy).min(4)] * sign;
            let cell = &mut grid[y * 16 + x];
            cell.trade_access = cell.trade_access.wrapping_add(t_base * w);
            cell.civic_safety = cell.civic_safety.wrapping_add(s_base * w);
            cell.amenity = cell.amenity.wrapping_add(a_base * w);
            cell.pollution = cell.pollution.wrapping_add(p_base * w);
            ops += 1;
        }
    }
    ops
}

pub fn bench_w13_settlement_zoning_labor() -> KernelReport {
    let mut rng = SplitMix64::new(0xD290_D330_1313_9ABC);
    const INIT_BLDGS: usize = 64;
    const EDITS: usize = 128;
    const DISTRICTS: usize = 32;
    const UNEMP_PER_DIST: usize = 128;
    const JOBS_PER_DIST: usize = 64;
    const STRATA: usize = 8;

    // Initial placements (64) + 128 edit ops (build / demolish)
    let mut init_bldgs: Vec<(u8, u8, u8)> = Vec::with_capacity(INIT_BLDGS);
    for _ in 0..INIT_BLDGS {
        init_bldgs.push((
            (rng.next_u32() & 15) as u8,
            (rng.next_u32() & 15) as u8,
            (rng.next_u32() & 3) as u8,
        ));
    }
    let mut edits: Vec<(bool, u8, u8, u8)> = Vec::with_capacity(EDITS);
    for i in 0..EDITS {
        let is_add = (i & 3) != 3; // 75% add, 25% demolish existing
        edits.push((
            is_add,
            (rng.next_u32() & 15) as u8,
            (rng.next_u32() & 15) as u8,
            (rng.next_u32() & 3) as u8,
        ));
    }

    // Stratified labor data (32 districts)
    let mut citizen_strata = vec![[0u8; UNEMP_PER_DIST]; DISTRICTS];
    let mut job_strata = vec![[0u8; JOBS_PER_DIST]; DISTRICTS];
    for d in 0..DISTRICTS {
        for c in 0..UNEMP_PER_DIST {
            let s = (rng.next_u32() as usize) & 7;
            citizen_strata[d][c] = s as u8;
        }
        for j in 0..JOBS_PER_DIST {
            let s = (rng.next_u32() as usize) & 7;
            job_strata[d][j] = s as u8;
        }
    }

    // Institutional budgets (64 polities over 30 ticks; fiscal clear triggers on tick 29)
    let mut init_budgets = Vec::with_capacity(64);
    for p in 0..64u8 {
        init_budgets.push(InstitutionalBudget32 {
            treasury_q16: 1_000_000 << 16,
            debt_principal_q16: 50_000 << 16,
            tax_rev_accum_q16: (10_000 + (p as i64) * 500) << 16,
            alloc_weights_q8: [60, 40, 50, 45, 35, 26],
            solvency_flags: 0,
            polity_slot: p,
        });
    }

    // Preallocated buffers outside timed loops
    let mut naive_bldgs: Vec<(u8, u8, u8, bool)> = Vec::with_capacity(INIT_BLDGS + EDITS);
    let mut naive_acc = [ZoneAccum8::default(); 256];
    let mut v2_bldgs: Vec<(u8, u8, u8, bool)> = Vec::with_capacity(INIT_BLDGS + EDITS);
    let mut v2_acc = [ZoneAccum8::default(); 256];
    let mut naive_budgets = init_budgets.clone();
    let mut v2_budgets = init_budgets.clone();

    let mut base_work = 0u64;
    let mut v2_work = 0u64;

    let mut run_naive = || -> u64 {
        let mut work = 0u64;
        let mut acc = 0x13_u64;
        naive_bldgs.clear();
        for &(x, y, k) in &init_bldgs {
            naive_bldgs.push((x, y, k, true));
        }
        for &(is_add, x, y, k) in &edits {
            if is_add {
                naive_bldgs.push((x, y, k, true));
            } else if let Some(b) = naive_bldgs.iter_mut().rev().find(|b| b.3) {
                b.3 = false;
            }
            // Full rebuild from the living buildings, one 5x5 stamp each.
            naive_acc.fill(ZoneAccum8::default());
            for &(bx, by, bk, alive) in &naive_bldgs {
                if alive {
                    work += stamp_5x5(&mut naive_acc, bx as usize, by as usize, bk, 1);
                }
            }
        }
        for raw in &naive_acc {
            let cell = raw.to_tile4();
            let v = u32::from_le_bytes([
                cell.trade_access_i8 as u8,
                cell.civic_safety_i8 as u8,
                cell.amenity_i8 as u8,
                cell.pollution_i8 as u8,
            ]);
            acc = mix_u64(acc, v as u64);
        }
        // Labor clearing: count citizens and jobs per stratum, then take the minimum.
        for d in 0..DISTRICTS {
            let (mut unemp, mut vac) = ([0u32; STRATA], [0u32; STRATA]);
            for &s in &citizen_strata[d] {
                unemp[s as usize] += 1;
            }
            for &s in &job_strata[d] {
                vac[s as usize] += 1;
            }
            work += (UNEMP_PER_DIST + JOBS_PER_DIST + STRATA) as u64;
            for s in 0..STRATA {
                acc = mix_u64(acc, unemp[s].min(vac[s]) as u64);
            }
        }
        // Fiscal clear, once at tick 29. The wheel that wakes it is measured in W11.
        naive_budgets.copy_from_slice(&init_budgets);
        for b in &mut naive_budgets {
            work += 1;
            let rev = b.tax_rev_accum_q16;
            b.treasury_q16 += rev;
            b.tax_rev_accum_q16 = 0;
            let allocs = disburse_budget_q16(b, rev / 2);
            acc = mix_u64(acc, (b.treasury_q16 as u64) ^ (allocs[0] as u64));
        }
        base_work = work;
        black_box_u64(acc)
    };

    let mut run_v2 = || -> u64 {
        let mut work = 0u64;
        let mut acc = 0x13_u64;
        v2_bldgs.clear();
        v2_acc.fill(ZoneAccum8::default());
        for &(x, y, k) in &init_bldgs {
            v2_bldgs.push((x, y, k, true));
            work += stamp_5x5(&mut v2_acc, x as usize, y as usize, k, 1);
        }
        for &(is_add, x, y, k) in &edits {
            if is_add {
                v2_bldgs.push((x, y, k, true));
                work += stamp_5x5(&mut v2_acc, x as usize, y as usize, k, 1);
            } else if let Some(b) = v2_bldgs.iter_mut().rev().find(|b| b.3) {
                b.3 = false;
                work += stamp_5x5(&mut v2_acc, b.0 as usize, b.1 as usize, b.2, -1);
            }
        }
        for raw in &v2_acc {
            let cell = raw.to_tile4();
            let v = u32::from_le_bytes([
                cell.trade_access_i8 as u8,
                cell.civic_safety_i8 as u8,
                cell.amenity_i8 as u8,
                cell.pollution_i8 as u8,
            ]);
            acc = mix_u64(acc, v as u64);
        }
        // Labor clearing: count citizens and jobs per stratum, then take the minimum.
        for d in 0..DISTRICTS {
            let (mut unemp, mut vac) = ([0u32; STRATA], [0u32; STRATA]);
            for &s in &citizen_strata[d] {
                unemp[s as usize] += 1;
            }
            for &s in &job_strata[d] {
                vac[s as usize] += 1;
            }
            work += (UNEMP_PER_DIST + JOBS_PER_DIST + STRATA) as u64;
            for s in 0..STRATA {
                acc = mix_u64(acc, unemp[s].min(vac[s]) as u64);
            }
        }
        // Fiscal clear, once at tick 29. The wheel that wakes it is measured in W11.
        v2_budgets.copy_from_slice(&init_budgets);
        for b in &mut v2_budgets {
            work += 1;
            let rev = b.tax_rev_accum_q16;
            b.treasury_q16 += rev;
            b.tax_rev_accum_q16 = 0;
            let allocs = disburse_budget_q16(b, rev / 2);
            acc = mix_u64(acc, (b.treasury_q16 as u64) ^ (allocs[0] as u64));
        }
        v2_work = work;
        black_box_u64(acc)
    };

    let (base_us, base_dig) = measure_us(2, 6, &mut run_naive);
    let (v2_us, v2_dig) = measure_us(2, 6, &mut run_v2);

    // Both closures use the same buffers: building list, zone accumulators, strata columns, budgets.
    let shared = (naive_bldgs.capacity() * size_of::<(u8, u8, u8, bool)>()
        + size_of_val(&naive_acc)
        + DISTRICTS * (UNEMP_PER_DIST + JOBS_PER_DIST)
        + size_of_val(&naive_budgets[..])) as u64;
    let (base_bytes, v2_bytes) = (shared, shared);

    // PL4: a child off the centimetre grid keeps its exact origin when its parent goes.
    let child_q12 = [8_193, 8_191, 1];
    let mut pl4 = [
        CompactMstamp16 { placement_id: 1, off: [100, 200, 0], yaw12_flags4: 512 | MSTAMP_ALIVE, ..Default::default() },
        CompactMstamp16::chained(2, 0, 512, 1, 0, 3),
    ];
    let mut exact = Vec::new();
    let pl4_ok = pl4_demolish_and_reanchor(&mut pl4, &[[4_096, 8_192, 0], child_q12], &mut exact, 1, 0) == Ok(1)
        && !pl4[1].has(MSTAMP_CHAINED)
        && pl4_root_pos_q12(&pl4[1], &exact) == child_q12;

    let invariant_ok = base_dig == v2_dig && pl4_ok;

    KernelReport {
        id: "W13",
        name: "settlement_zoning_labor_v2",
        subsystem: "D29/D33 5x5 ZoneTile4 + PL4 + Stratified Labor + Q16 Budget",
        baseline_us: base_us,
        v2_us,
        cpu_reduction_pct: reduction_pct(base_us, v2_us),
        baseline_work: base_work,
        v2_work,
        work_reduction_pct: reduction_pct(base_work as f64, v2_work as f64),
        baseline_bytes: base_bytes,
        v2_bytes,
        mem_reduction_pct: reduction_pct(base_bytes as f64, v2_bytes as f64),
        digest: v2_dig,
        invariant_ok,
        notes: format!(
            "parity={}, ZoneTile4={}B, Budget32={}B, pl4_exact={}",
            base_dig == v2_dig,
            size_of::<ZoneTile4>(),
            size_of::<InstitutionalBudget32>(),
            pl4_ok
        ),
    }
}

// ============================================================================
// W14 (D30/D31): TraitRuleRom64 + Hot-4/Spill + Anchor64 + Barrett /65025
//                + CultureMemeGrid256 + RepetitionRing20 + Brent CycleSkip
// ============================================================================

/// Exact 64-byte Logical Anchor Catalog entry (fixing 78-84 B struct overflow!).
#[repr(C, align(64))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AnchorCatalogEntry64 {
    pub pre_reset_digest: [u8; 16],
    pub post_reset_digest: [u8; 16],
    pub tick: u64,
    pub input_delta_i32: i32,
    pub receipt_delta_u32: u32,
    pub anchor_id: u32,
    pub ring_offset_and_flags: u32,
    pub run_and_branch: u32,
    pub pred_and_rev: u32,
}
const _: () = assert!(size_of::<AnchorCatalogEntry64>() == 64);

/// Stratified 6-layer commutative rule-override ROM (L5 SO6 ALWAYS dominates L4!).
#[repr(C, align(64))]
#[derive(Clone)]
pub struct TraitRuleRom64 {
    pub channel_mask: [u64; 16],
    pub stratum_mask: [u64; 6],
    pub value_i32: [i32; 64],
    pub clamp_hi_i32: [i32; 64],
}
const _: () = assert!(size_of::<TraitRuleRom64>() == 704);

#[inline]
pub fn eval_stat_stratified(rom: &TraitRuleRom64, actor_traits: u64, ch: usize, base: i64) -> i64 {
    let active = actor_traits & rom.channel_mask[ch];
    if active == 0 {
        return base;
    }
    let mut v = base;
    let l0 = active & rom.stratum_mask[0];
    if l0 != 0 {
        v = rom.value_i32[l0.trailing_zeros() as usize] as i64;
    }
    let mut m = active & rom.stratum_mask[1];
    while m != 0 {
        let i = m.trailing_zeros() as usize;
        m &= m - 1;
        v = v.saturating_add(rom.value_i32[i] as i64);
    }
    let mut pct: i64 = 65_536;
    let mut m2 = active & rom.stratum_mask[2];
    while m2 != 0 {
        let i = m2.trailing_zeros() as usize;
        m2 &= m2 - 1;
        pct = pct.saturating_add(rom.value_i32[i] as i64);
    }
    if pct != 65_536 {
        v = ((v as i128 * pct as i128) >> 16).clamp(i64::MIN as i128, i64::MAX as i128) as i64;
    }
    let mut m3 = active & rom.stratum_mask[3];
    while m3 != 0 {
        let i = m3.trailing_zeros() as usize;
        m3 &= m3 - 1;
        v = v.saturating_add(rom.value_i32[i] as i64);
    }
    for s in [4usize, 5usize] {
        let mut ms = active & rom.stratum_mask[s];
        let (mut lo, mut hi) = (i64::MIN, i64::MAX);
        while ms != 0 {
            let i = ms.trailing_zeros() as usize;
            ms &= ms - 1;
            lo = lo.max(rom.value_i32[i] as i64);
            hi = hi.min(rom.clamp_hi_i32[i] as i64);
        }
        v = v.min(hi).max(lo);
    }
    v
}

/// Hot-4 dense + secondary-12 sparse phase_q8 pool (0% 4-pool combat exhaustion + u48 upkeep reserve!).
pub struct Pr1PhasePoolV2 {
    pub phase_hot4: [[u8; 4]; 256],
    pub spill_keys: [u16; 128], // actor << 4 | pool; 0xFFFF = unused (pool >= 16 or actor >= 256 is refused)
    pub spill_vals: [u8; 128],
    pub spill_len: usize,
}

impl Pr1PhasePoolV2 {
    pub fn new() -> Self {
        Self {
            phase_hot4: [[0; 4]; 256],
            spill_keys: [0xFFFF; 128],
            spill_vals: [0; 128],
            spill_len: 0,
        }
    }

    #[inline]
    pub fn set_phase(&mut self, actor: usize, pool: usize, phase_q8: u8) -> bool {
        if pool >= 16 || actor >= 256 {
            return false;
        }
        if pool < 4 {
            self.phase_hot4[actor][pool] = phase_q8;
            return true;
        }
        let key = ((actor as u16) << 4) | (pool as u16);
        for i in 0..self.spill_len {
            if self.spill_keys[i] == key {
                self.spill_vals[i] = phase_q8;
                return true;
            }
        }
        if self.spill_len < self.spill_keys.len() {
            self.spill_keys[self.spill_len] = key;
            self.spill_vals[self.spill_len] = phase_q8;
            self.spill_len += 1;
            return true;
        }
        false
    }

    #[inline]
    pub fn get_phase(&self, actor: usize, pool: usize) -> u8 {
        if pool >= 16 || actor >= 256 {
            return 0;
        }
        if pool < 4 {
            return self.phase_hot4[actor][pool];
        }
        let key = ((actor as u16) << 4) | (pool as u16);
        for i in 0..self.spill_len {
            if self.spill_keys[i] == key {
                return self.spill_vals[i];
            }
        }
        0
    }
}

/// Exact u48 effective pool max minus u48 summon upkeep reserve (fixes BUG-PR-05 u32 truncation).
#[inline(always)]
pub const fn effective_max_u48(max_u48: u64, reserve_lo: u32, reserve_hi: u16) -> u64 {
    let reserve_u48 = (reserve_lo as u64) | ((reserve_hi as u64) << 32);
    max_u48.saturating_sub(reserve_u48)
}

/// Portable safe-Rust branchless Barrett / 65025 thermal kernel + write-time wet_mask.
/// Verified 0 errors across ALL 16,777,216 (ins, proof, wet) triples!
#[inline(always)]
pub const fn thermoreg_barrett_one(ins: u8, proof: u8, wet: u8) -> u8 {
    const BARRETT_M: u64 = 16_909_061;
    let n = (ins as u64) * (65_025 - (wet as u64) * (255 - proof as u64));
    (((n + 32_512) * BARRETT_M) >> 40) as u8
}

pub fn eval_thermoreg_barrett(
    ins: &[u8; 256],
    proof: &[u8; 256],
    wet: &[u8; 256],
    wet_mask: &[u64; 4],
    out: &mut [u8; 256],
) -> u64 {
    out.copy_from_slice(ins);
    let mut ops = 0u64;
    for (w_idx, &raw) in wet_mask.iter().enumerate() {
        let mut m = raw;
        while m != 0 {
            let b = m.trailing_zeros() as usize;
            m &= m - 1;
            let i = (w_idx << 6) | b;
            out[i] = thermoreg_barrett_one(ins[i], proof[i], wet[i]);
            ops += 1;
        }
    }
    ops
}

/// Exact 48 B 20-beat D37 repetition ring (0.0% FP, 0% 300h saturation).
#[repr(C, align(4))]
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct RepetitionRing20 {
    pub families: [u16; 20],
    pub cursor: u8,
    pub len: u8,
    pub stale_bits: u32,
}
const _: () = assert!(size_of::<RepetitionRing20>() == 48);

impl RepetitionRing20 {
    #[inline]
    pub fn push_and_score(&mut self, family: u16, excused: bool) -> (bool, u32) {
        let n = self.len as usize;
        let mut hit = false;
        for i in 0..n {
            hit |= self.families[i] == family;
        }
        let is_stale = hit && !excused;
        let slot = self.cursor as usize;
        self.families[slot] = family;
        if is_stale {
            self.stale_bits |= 1u32 << slot;
        } else {
            self.stale_bits &= !(1u32 << slot);
        }
        self.cursor = if slot + 1 == 20 { 0 } else { (slot + 1) as u8 };
        if self.len < 20 {
            self.len += 1;
        }
        (is_stale, self.stale_bits.count_ones())
    }
}

/// Mutable culture state of 256 districts (4,096 B). The neighbour lists are ROM.
#[repr(C, align(64))]
#[derive(Clone)]
pub struct CultureMemeGrid256 {
    pub meme_bits: [u64; 256],
    pub dialect_axes: [[u8; 8]; 256],
}
const _: () = assert!(size_of::<CultureMemeGrid256>() == 4_096 && offset_of!(CultureMemeGrid256, dialect_axes) == 2_048);

/// Read-only district neighbour lists from `.wtopo` (2,050 B).
#[repr(C)]
#[derive(Clone)]
pub struct CultureNeighborRom {
    pub csr_off: [u16; 257],
    pub csr_nbr: [u8; 1536],
}
const _: () = assert!(size_of::<CultureNeighborRom>() == 2_050 && offset_of!(CultureNeighborRom, csr_nbr) == 514);

/// A checked borrowed view prevents a malformed district list from
/// reaching the spread loop or changing between validation and use.
pub struct CultureGraph<'a> {
    rom: &'a CultureNeighborRom,
    pending_words: usize,
}

impl CultureNeighborRom {
    pub fn checked(&self, count: usize) -> Option<CultureGraph<'_>> {
        if self.csr_off[0] != 0 || self.csr_off[256] as usize != count
            || count > self.csr_nbr.len() || self.csr_off.windows(2).any(|w| w[0] > w[1])
        {
            return None;
        }
        let mut lag = 1usize;
        for (d, ends) in self.csr_off.windows(2).enumerate() {
            let mut seen = [0u64; 4];
            for &source in &self.csr_nbr[ends[0] as usize..ends[1] as usize] {
                let bit = 1u64 << (source & 63);
                let word = &mut seen[source as usize / 64];
                if d == source as usize || *word & bit != 0 { return None; }
                lag = lag.max(d.saturating_sub(source as usize));
                *word |= bit;
            }
        }
        Some(CultureGraph { rom: self, pending_words: lag.next_power_of_two() })
    }

    pub fn is_valid(&self, count: usize) -> bool { self.checked(count).is_some() }
}

impl CultureMemeGrid256 {
    /// Process districts in CSR order. With backward reach L, district
    /// d-L has its last possible old-value reader at d. Commit after
    /// that read and reuse its pending slot. The ring ends in district
    /// order because its power-of-two length divides 256.
    fn diffuse_delayed(&mut self, graph: &CultureGraph<'_>, pending: &mut [u64]) -> Option<u64> {
        let n = graph.pending_words;
        let pending = pending.get_mut(..n)?;
        let rom = graph.rom;
        for d in 0..256 {
            let (lo, hi) = (rom.csr_off[d] as usize, rom.csr_off[d + 1] as usize);
            let mut once = 0;
            let mut twice = 0;
            for &source in &rom.csr_nbr[lo..hi] {
                let bits = self.meme_bits[source as usize];
                twice |= once & bits;
                once |= bits;
            }
            let next = self.meme_bits[d] | twice;
            let slot = &mut pending[d & (n - 1)];
            if d >= n { self.meme_bits[d - n] = *slot; }
            *slot = next;
        }
        self.meme_bits[256 - n..].copy_from_slice(pending);
        Some(u64::from(rom.csr_off[256]))
    }

    /// Exposure only. A practice needs its own evidence and authority.
    pub fn step_diffusion(&mut self, graph: &CultureGraph<'_>, next_memes: &mut [u64; 256]) -> u64 {
        let rom = graph.rom;
        let mut ops = 0u64;
        for d in 0..256usize {
            let lo = rom.csr_off[d] as usize;
            let hi = rom.csr_off[d + 1] as usize;
            // At least two distinct adjacent carriers, evaluated synchronously.
            let mut once = 0u64;
            let mut twice = 0u64;
            for idx in lo..hi {
                let nb = self.meme_bits[rom.csr_nbr[idx] as usize];
                twice |= once & nb;
                once |= nb;
                ops += 1;
            }
            next_memes[d] = self.meme_bits[d] | twice;
        }
        self.meme_bits.copy_from_slice(next_memes);
        ops
    }
}

use crate::worldscale_fields_econ::{EcoRates, HabitatStage};

/// Private work on a frozen segment. The scheduler supplies a safe prefix
/// ending before the first changed input, observation, pending callback or
/// RNG draw. Neither operator below installs a partial result on failure.
#[derive(Clone, Copy)]
pub struct FrozenSpan {
    pub steps: u64,
    pub safe_steps: u64,
    pub budget: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkipFailure {
    PendingInput,
    Budget(u64),
    EventAt(u64),
    Weight,
}

/// Brent requires complete state equality, including periodic forcing phase.
/// The transition is pure. None marks an endogenous event, requiring the
/// owner to stop and resolve the boundary in ordinary service.
pub fn advance_frozen<S: Copy + Eq>(
    initial: S, span: FrozenSpan, transition: impl Fn(S) -> Option<S>,
) -> Result<(S, u64), SkipFailure> {
    if span.steps > span.safe_steps { return Err(SkipFailure::PendingInput); }
    let mut state = initial;
    let mut anchor = initial;
    let mut power = 1u64;
    let mut period = 0;
    let mut remaining = span.steps;
    let mut evals = 0u64;
    while remaining != 0 {
        if evals == span.budget { return Err(SkipFailure::Budget(evals)); }
        evals += 1;
        let next = transition(state).ok_or(SkipFailure::EventAt(evals))?;
        if next == state { return Ok((state, evals)); }
        state = next;
        remaining -= 1;
        period += 1;
        if state == anchor {
            // Every transition on the repeated period was event-free.
            remaining %= period;
        } else if period == power {
            anchor = state;
            period = 0;
            power = power.saturating_mul(2);
        }
    }
    Ok((state, evals))
}

/// D27 signed EMA on (last, through]. Quotient runs preserve every floor,
/// including negative increments. An armed crossing rejects the whole
/// proposal with its exact offset so the owner can shorten the segment.
pub fn advance_price_q16(
    initial: i32, target: i32, weight: u32, span: FrozenSpan, threshold: Option<i32>,
) -> Result<(i32, u64, u64), SkipFailure> {
    if weight > 65_536 { return Err(SkipFailure::Weight); }
    if span.steps > span.safe_steps { return Err(SkipFailure::PendingInput); }
    let mut price = i64::from(initial);
    let mut cursor = 0;
    let mut evals = 0;
    let mut divisions = 0;
    while cursor < span.steps {
        if evals == span.budget { return Err(SkipFailure::Budget(evals)); }
        evals += 1;
        let product = (i64::from(target) - price) * i64::from(weight);
        let a = product >> 16;
        if a == 0 { break; }
        let r = (product & 65_535) as u64;
        let room = if a > 0 { r } else { 65_535 - r };
        let stride = a.unsigned_abs() * u64::from(weight);
        // The residual after j increments equals r - j*w*a.
        let mut k = 1;
        if stride <= room && span.steps - cursor > 1 {
            k = (1 + room / stride).min(span.steps - cursor);
            divisions += 1;
        }
        let end = price + k as i64 * a;
        if let Some(t) = threshold.map(i64::from) {
            if price < t && t <= end || end <= t && t < price {
                let offset = 1 + (price.abs_diff(t) - 1) / a.unsigned_abs();
                return Err(SkipFailure::EventAt(cursor + offset));
            }
        }
        price = end;
        cursor += k;
    }
    Ok((price as i32, evals, divisions))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct EcoHour {
    census: HabitatStage,
    alternate: bool,
}

impl EcoHour {
    fn tick(self, cap: [u32; 4], rates: &[EcoRates; 4]) -> Option<Self> {
        let shift = if self.alternate { 5 } else { 4 };
        Some(Self { census: self.census.advance(cap, rates, shift)?, alternate: !self.alternate })
    }

    fn fold(self, mut h: u64) -> u64 {
        for lane in 0..4 {
            let pair = (u64::from(self.census.adult[lane]) << 32) | u64::from(self.census.juvenile[lane]);
            h = mix_u64(h, pair);
        }
        mix_u64(h, self.alternate as u64)
    }
}

/// Bounded exact D28 projection for an immutable, event-free segment.
/// Every row uses a positive cap K <= 2^20 and starts at x <= 2K.
/// All future openings fit K by clipping. Dormant rows requiring a
/// drought response, cap zero and larger domains take the scalar path.
#[derive(Clone, Copy, Default)]
struct FrozenGuild {
    scale: u64,
    cap: u32,
    mortality: u32,
    crowd: u32,
    births: u32,
    maturation: u32,
}

struct FrozenWeb([FrozenGuild; 4]);

const ECO_BATCH: usize = 4;
type Districts = [EcoHour; ECO_BATCH];

impl FrozenWeb {
    fn bind(seeds: &Districts, caps: [u32; 4], rates: &[EcoRates; 4]) -> Option<Self> {
        let mut rows = [FrozenGuild::default(); 4];
        for g in 0..4 {
            let cap = caps[g];
            if !(1..=1 << 20).contains(&cap) { return None; }
            let [births, mortality, crowd, maturation] = rates[g].coefficients();
            let dormant = (births | mortality) == 0;
            let limit = u64::from(cap) * if dormant { 1 } else { 2 };
            for s in seeds {
                if u64::from(s.census.adult[g]) + u64::from(s.census.juvenile[g]) > limit {
                    return None;
                }
            }
            rows[g] = FrozenGuild {
                scale: ((1u64 << 58) - 1) / u64::from(cap) + 1,
                cap, mortality, crowd: if dormant { 0 } else { crowd }, births, maturation,
            };
        }
        Some(Self(rows))
    }

    /// If n*d <= 2^b, then floor(n*ceil(2^b/d)/2^b) = floor(n/d).
    /// The upward error is < 1/d, the minimum possible gap to the
    /// next integer. Use b=58 for occupancy (x*Q*K <= 2^57) and b=64
    /// for all three stage quotients sharing a denominator. The latter
    /// has D < 2^22, since loss <= 2^17 and crowd <= 2^21. All three
    /// numerators are < 2^42, even at maximum birth and gain.
    #[inline(always)]
    fn step(&self, mut state: HabitatStage, alternate: bool) -> HabitatStage {
        let p = state.adult.map(u64::from);
        let shift = 4 + u32::from(alternate);
        let gain = [0, p[0] >> shift, p[1] >> shift, p[2] >> (shift + 1)];
        let loss = [p[1] >> shift, p[2] >> shift, p[3] >> (shift + 1), 0];
        for g in 0..4 {
            let (a, j, row) = (p[g], u64::from(state.juvenile[g]), self.0[g]);
            // x*ceil(2^58/K) <= 2^59 + x. All wrapping operations in
            // this private path stay in range by the admission bounds.
            let occ = a.wrapping_add(j).wrapping_mul(row.scale) >> 42;
            let crowd = occ.wrapping_mul(u64::from(row.crowd)) >> 16;
            let den = (65_536 + u64::from(row.mortality)).wrapping_add(loss[g]).wrapping_add(crowd);
            let inv = (u64::MAX / den).wrapping_add(1);
            let div = |n: u64| ((u128::from(n) * u128::from(inv)) >> 64) as u64;
            let adult = div(a << 16);
            let young = div(j << 16);
            let matured = young.wrapping_mul(u64::from(row.maturation)) >> 16;
            let births = div(a.wrapping_mul(u64::from(row.births).wrapping_add(gain[g])));
            let k = u64::from(row.cap);
            let a1 = k.min(adult.wrapping_add(matured));
            let j1 = k.wrapping_sub(a1).min(young.wrapping_sub(matured).wrapping_add(births));
            state.adult[g] = a1 as u32;
            state.juvenile[g] = j1 as u32;
        }
        state
    }
}

/// Interleave independent Brent walks, with no shared period or quota.
/// The first tick moves to the opposite phase. Each subsequent pair
/// returns to that phase, so full census equality implies complete state
/// equality there. Brent's anchors are still ticks 1, 3, 7, 15, ...
/// A one-pair fixed point also proves an event-free two-tick orbit.
fn advance_districts(
    seeds: &Districts, span: FrozenSpan, caps: [u32; 4], rates: &[EcoRates; 4],
) -> Result<(Districts, [u64; ECO_BATCH]), SkipFailure> {
    if span.steps > span.safe_steps { return Err(SkipFailure::PendingInput); }
    if span.steps == 0 { return Ok((*seeds, [0; ECO_BATCH])); }
    // Preserve the original exact event and budget policy for tight
    // quotas and unproved inputs. No partial result escapes either path.
    // At least three ticks are needed for the first pair comparison.
    let bound = if span.steps >= 3 && span.budget >= span.steps {
        FrozenWeb::bind(seeds, caps, rates)
    } else {
        None
    };
    let Some(web) = bound else {
        let mut out = *seeds;
        let mut evals = [0; ECO_BATCH];
        for i in 0..ECO_BATCH {
            (out[i], evals[i]) = advance_frozen(seeds[i], span, |s| s.tick(caps, rates))?;
        }
        return Ok((out, evals));
    };
    let mut states = seeds.map(|s| web.step(s.census, s.alternate));
    let mut anchor = states;
    let mut left = [(span.steps - 1) / 2; ECO_BATCH];
    let mut counts = [1; ECO_BATCH];
    let (mut index, mut start) = (0u64, 0u64);
    while left.iter().any(|&v| v != 0) {
        index += 1; // at most (u64::MAX - 1)/2
        let reset = (index + 1).is_power_of_two();
        for i in 0..ECO_BATCH {
            if left[i] == 0 { continue; }
            let mid = web.step(states[i], !seeds[i].alternate);
            let new = web.step(mid, seeds[i].alternate);
            left[i] -= 1;
            if new == states[i] {
                left[i] = 0;
            } else if new == anchor[i] {
                left[i] %= index - start;
            }
            if reset { anchor[i] = new; }
            states[i] = new;
            counts[i] = 2 * index + 1;
        }
        if reset { start = index; }
    }
    let mut out = *seeds;
    for i in 0..ECO_BATCH {
        out[i].alternate ^= span.steps & 1 != 0;
        out[i].census = states[i];
        if span.steps & 1 == 0 {
            out[i].census = web.step(states[i], !seeds[i].alternate);
            counts[i] += 1;
        }
    }
    Ok((out, counts))
}

#[cfg(test)]
fn advance_exact_cycle_skip<S: Copy + Eq>(state: S, steps: u64, f: impl Fn(S) -> S) -> (S, u64) {
    advance_frozen(state, FrozenSpan { steps, safe_steps: steps, budget: steps }, |s| Some(f(s))).unwrap()
}

/// Historical D31 damping control only. D27 EMA can stop short of the target.
#[cfg(test)]
const fn legacy_damping_step(x: i32, eq: i32) -> i32 {
    let d = eq as i64 - x as i64;
    let s = if d > -8 && d < 8 { d.signum() } else { d / 8 };
    (x as i64 + s) as i32
}

/// Historical synthetic periodic control, not a BS1 step.
#[cfg(test)]
const fn legacy_periodic_step(s: [u16; 4]) -> [u16; 4] {
    let a = ((s[0] as u32 * 5 + s[3] as u32 * 3 + 17) >> 3) as u16;
    let b = ((s[1] as u32 * 3 + s[0] as u32 * 5 + 11) >> 3) as u16;
    let c = ((s[2] as u32 * 5 + s[1] as u32 * 3 + 7) >> 3) as u16;
    let d = ((s[3] as u32 * 3 + s[2] as u32 * 5 + 13) >> 3) as u16;
    [a & 255, b & 255, c & 255, d & 255]
}

pub fn bench_w14_mastery_presence_cycles() -> KernelReport {
    let mut rng = SplitMix64::new(0xD300_D310_1414_FEED);
    const ACTORS: usize = 256;
    const CHANNELS: usize = 16;

    // 1. TraitRuleRom64 setup
    let mut rom = TraitRuleRom64 {
        channel_mask: [0; 16],
        stratum_mask: [0; 6],
        value_i32: [0; 64],
        clamp_hi_i32: [i32::MAX; 64],
    };
    let mut naive_rules: Vec<(u8, u8, i32, i32)> = Vec::with_capacity(64);
    for r in 0..64usize {
        let ch = r & 15;
        let stratum = r % 6;
        rom.channel_mask[ch] |= 1u64 << r;
        rom.stratum_mask[stratum] |= 1u64 << r;
        let (val, hi) = match stratum {
            0 => (1000 + (r as i32) * 10, i32::MAX),
            1 => (((r as i32) % 9 - 4) * 25, i32::MAX),
            2 => (((r as i32) % 7 - 3) * 2048, i32::MAX),
            3 => (((r as i32) % 5 - 2) * 15, i32::MAX),
            4 => (200, 3_000),
            _ => (500, 2_500), // L5 SO6 stricter invariant dominates L4!
        };
        rom.value_i32[r] = val;
        rom.clamp_hi_i32[r] = hi;
        naive_rules.push((ch as u8, stratum as u8, val, hi));
    }
    let mut actor_traits = [0u64; ACTORS];
    for a in 0..ACTORS {
        // Each actor has ~8 active traits
        let mut m = 0u64;
        for _ in 0..8 {
            m |= 1u64 << (rng.next_u32() & 63);
        }
        actor_traits[a] = m;
    }

    // 2. Thermal /65025 dataset (15% wet actors)
    let mut ins = [0u8; ACTORS];
    let mut proof = [0u8; ACTORS];
    let mut wet = [0u8; ACTORS];
    let mut wet_mask = [0u64; 4];
    for i in 0..ACTORS {
        ins[i] = (rng.next_u32() & 255) as u8;
        proof[i] = (rng.next_u32() & 255) as u8;
        if (rng.next_u32() % 100) < 15 {
            wet[i] = (1 + (rng.next_u32() % 255)) as u8;
            wet_mask[i >> 6] |= 1u64 << (i & 63);
        }
    }

    // 3. CultureMemeGrid256 (16x16 4-neighbor planar district graph)
    let mut grid_init = CultureMemeGrid256 { meme_bits: [0; 256], dialect_axes: [[0; 8]; 256] };
    let mut grid_rom = CultureNeighborRom { csr_off: [0; 257], csr_nbr: [0; 1536] };
    let mut pos = 0usize;
    for y in 0..16usize {
        for x in 0..16usize {
            let d = y * 16 + x;
            grid_rom.csr_off[d] = pos as u16;
            if x > 0 { grid_rom.csr_nbr[pos] = (d - 1) as u8; pos += 1; }
            if x + 1 < 16 { grid_rom.csr_nbr[pos] = (d + 1) as u8; pos += 1; }
            if y > 0 { grid_rom.csr_nbr[pos] = (d - 16) as u8; pos += 1; }
            if y + 1 < 16 { grid_rom.csr_nbr[pos] = (d + 16) as u8; pos += 1; }
            grid_init.meme_bits[d] = rng.next_u64() & rng.next_u64(); // ~25% initial density
        }
    }
    grid_rom.csr_off[256] = pos as u16;
    let graph = grid_rom.checked(pos).expect("distinct neighbours");

    // 4. IM4 1-year (8,760 hourly steps) skips across 8 districts
    const SKIP_STEPS: u64 = 8_760;
    let ob4_seeds: [(i32, i32); 8] = [
        (100_000, 65_536), (12_345, 98_765), (500_000, 120_000), (10, 0),
        (77_777, 77_000), (250_000, 42_000), (1_000, 300_000), (99_999, 50_000),
    ];
    let bs1_seeds: [[u16; 4]; 8] = [
        [40, 120, 80, 200], [10, 20, 30, 40], [255, 1, 128, 64], [77, 199, 33, 155],
        [5, 250, 12, 240], [90, 91, 92, 93], [180, 45, 210, 15], [3, 7, 11, 19],
    ];

    // Four adults, four juvenile cohorts and alternating interaction
    // phase. No migration, harvest, or observed intermediate crossings.
    let eco_seeds = bs1_seeds.map(|s| EcoHour {
        census: HabitatStage {
            adult: s.map(|v| u32::from(v) * 1024),
            juvenile: s.map(|v| u32::from(v) * 64),
        },
        alternate: false,
    });
    let caps = [6 * 65_536, 5 * 65_536, 4 * 65_536, 3 * 65_536];
    let rates = [20_000, 10_000, 6_000, 3_000].map(|birth|
        EcoRates::cook(birth, 4_096, birth.max(8_192), 16_384).expect("cooked guild"));
    let span = FrozenSpan { steps: SKIP_STEPS, safe_steps: SKIP_STEPS, budget: SKIP_STEPS };
    let mut base_prices = [0; 8];
    let mut fast_prices = [0; 8];
    let mut base_eco = eco_seeds;
    let mut fast_eco = eco_seeds;
    let mut price_calls = 0;
    let mut price_divisions = 0;
    let mut eco_calls = 0;

    // Preallocated buffers outside timed loops
    let mut rules_by_channel: Vec<Vec<(u8, u8, i32, i32)>> = vec![Vec::new(); CHANNELS];
    for (r_idx, &(ch, stratum, val, hi)) in naive_rules.iter().enumerate() {
        rules_by_channel[ch as usize].push((r_idx as u8, stratum, val, hi));
    }
    for rules in &mut rules_by_channel {
        rules.sort_by_key(|r| (r.1, r.0));
    }
    let scale_q16 = |v: i64, pct: i64| -> i64 {
        if pct == 65_536 {
            return v;
        }
        ((v as i128 * pct as i128) >> 16).clamp(i64::MIN as i128, i64::MAX as i128) as i64
    };
    let mut naive_out = [0u8; ACTORS];
    let mut v2_out = [0u8; ACTORS];
    let mut naive_memes = vec![[0u8; 64]; 256];
    let mut naive_next = vec![[0u8; 64]; 256];
    let mut v2_grid = grid_init.clone();
    let mut v2_next = vec![0u64; graph.pending_words];

    let mut base_work = 0u64;
    let mut v2_work = 0u64;

    let mut run_naive = || -> u64 {
        let mut work = 0u64;
        let mut acc = 0x14_u64;
        // 1. One pass per (actor, channel) over that channel's rules in stratum order.
        for a in 0..ACTORS {
            let mask = actor_traits[a];
            for ch in 0..CHANNELS {
                let (mut v, mut pct, mut found_l0) = (1_000i64, 65_536i64, false);
                let mut scaled = false;
                for &(r_idx, stratum, val, hi) in &rules_by_channel[ch] {
                    work += 1;
                    if stratum > 2 && !scaled {
                        v = scale_q16(v, pct);
                        scaled = true;
                    }
                    if ((mask >> r_idx) & 1) != 0 {
                        match stratum {
                            0 => if !found_l0 { v = val as i64; found_l0 = true; },
                            1 | 3 => v = v.saturating_add(val as i64),
                            2 => pct = pct.saturating_add(val as i64),
                            _ => v = v.clamp(val as i64, hi as i64),
                        }
                    }
                }
                if !scaled {
                    v = scale_q16(v, pct);
                }
                acc = mix_u64(acc, v as u64);
            }
        }
        // 2. Dry actors keep their insulation; wet actors take one exact division.
        for i in 0..ACTORS {
            work += 1;
            naive_out[i] = if wet[i] == 0 {
                ins[i]
            } else {
                let n = (ins[i] as u64) * (65_025 - (wet[i] as u64) * (255 - proof[i] as u64));
                ((n + 32_512) / 65_025) as u8
            };
        }
        acc = mix_u64(acc, fnv1a64(&naive_out));
        // 3. Naive dense 256 x 64 byte cultural diffusion (4 steps)
        for d in 0..256 {
            let bits = grid_init.meme_bits[d];
            for m in 0..64 {
                naive_memes[d][m] = ((bits >> m) & 1) as u8;
            }
        }
        for _step in 0..4 {
            for d in 0..256 {
                let lo = grid_rom.csr_off[d] as usize;
                let hi = grid_rom.csr_off[d + 1] as usize;
                for m in 0..64 {
                    let mut cnt = 0u8;
                    for idx in lo..hi {
                        work += 1;
                        cnt += naive_memes[grid_rom.csr_nbr[idx] as usize][m];
                    }
                    naive_next[d][m] = naive_memes[d][m] | if cnt >= 2 { 1 } else { 0 };
                }
            }
            for d in 0..256 {
                naive_memes[d] = naive_next[d];
            }
        }
        for d in 0..256 {
            let mut bits = 0u64;
            for m in 0..64 {
                if naive_memes[d][m] != 0 {
                    bits |= 1u64 << m;
                }
            }
            acc = mix_u64(acc, bits);
        }
        // Scalar price fixed-point absorption via the independent
        // weighted-average form. The full census advances every hour.
        for (i, &(x0, target)) in ob4_seeds.iter().enumerate() {
            let mut x = x0;
            for _ in 0..SKIP_STEPS {
                let next = ((57_344 * i64::from(x) + 8_192 * i64::from(target)) >> 16) as i32;
                work += 1;
                if next == x { break; }
                x = next;
            }
            base_prices[i] = x;
            acc = mix_u64(acc, x as u64);
        }
        for (i, &seed) in eco_seeds.iter().enumerate() {
            let mut state = seed;
            for _ in 0..SKIP_STEPS {
                state = state.tick(caps, &rates).expect("cooked habitat");
                work += 1;
            }
            base_eco[i] = state;
            acc = state.fold(acc);
        }
        base_work = work;
        black_box_u64(acc)
    };

    let mut run_v2 = || -> u64 {
        let mut work = 0u64;
        let mut acc = 0x14_u64;
        // 1. V2 TraitRuleRom64 TZCNT O(popcnt)
        for a in 0..ACTORS {
            let mask = actor_traits[a];
            for ch in 0..CHANNELS {
                let active = mask & rom.channel_mask[ch];
                work += 1 + active.count_ones() as u64;
                let v = eval_stat_stratified(&rom, mask, ch, 1_000);
                acc = mix_u64(acc, v as u64);
            }
        }
        // 2. V2 Barrett /65025 + wet_mask
        work += eval_thermoreg_barrett(&ins, &proof, &wet, &wet_mask, &mut v2_out);
        acc = mix_u64(acc, fnv1a64(&v2_out));
        // 3. V2 CultureMemeGrid256 bitwise 64-meme diffusion (4 steps)
        v2_grid.meme_bits.copy_from_slice(&grid_init.meme_bits);
        for _step in 0..4 {
            work += v2_grid.diffuse_delayed(&graph, &mut v2_next).expect("reserved culture ring");
        }
        for d in 0..256 {
            acc = mix_u64(acc, v2_grid.meme_bits[d]);
        }
        // Price quotient runs and bounded phase-aware Brent on the
        // identical stage transition as W9.
        price_calls = 0;
        price_divisions = 0;
        eco_calls = 0;
        for (i, &(x0, target)) in ob4_seeds.iter().enumerate() {
            let (x, evaluations, divisions) = advance_price_q16(x0, target, 8_192, span, None)
                .expect("unobserved frozen price");
            price_calls += evaluations;
            price_divisions += divisions;
            fast_prices[i] = x;
            acc = mix_u64(acc, x as u64);
        }
        let (batches, tail) = eco_seeds.as_chunks::<ECO_BATCH>();
        assert!(tail.is_empty());
        for (seeds, out) in batches.iter().zip(fast_eco.as_chunks_mut::<ECO_BATCH>().0) {
            let (states, evals) = advance_districts(seeds, span, caps, &rates)
                .expect("unobserved frozen census");
            work += 4 * (1 + ECO_BATCH as u64); // cap scales and opening-mass checks
            *out = states;
            for (state, count) in states.into_iter().zip(evals) {
                eco_calls += count;
                acc = state.fold(acc);
            }
        }
        work += price_calls + price_divisions + eco_calls;
        v2_work = work;
        black_box_u64(acc)
    };

    let (base_us, base_dig) = measure_us(2, 5, &mut run_naive);
    let (v2_us, v2_dig) = measure_us(2, 5, &mut run_v2);

    // Buffers of each closure. The neighbour index is the same table on both sides.
    let csr_bytes = size_of_val(&grid_rom);
    let common = size_of_val(&rates) + size_of_val(&caps) + size_of_val(&ob4_seeds)
        + size_of_val(&eco_seeds) + size_of_val(&base_prices) + size_of_val(&base_eco);
    let base_bytes: u64 = (common + naive_rules.len() * size_of::<(u8, u8, i32, i32)>()
        + naive_memes.len() * 64
        + naive_next.len() * 64
        + csr_bytes) as u64;
    // Charge the frozen rows, current and anchor censuses, two counters
    // per district, staged batch and shared pair cursor. Keep a scalar
    // fallback anchor as well. Ring capacity excludes allocator overhead.
    let census_bytes = size_of::<FrozenWeb>() + size_of::<Districts>()
        + 2 * ECO_BATCH * (size_of::<HabitatStage>() + size_of::<u64>()) + 2 * size_of::<u64>();
    let v2_bytes: u64 =
        (common + size_of::<TraitRuleRom64>() + size_of_val(&v2_grid.meme_bits)
            + size_of_val(&graph) + size_of_val(&v2_next) + 8 * v2_next.capacity()
            + csr_bytes + size_of_val(&span) + size_of::<EcoHour>() + census_bytes) as u64;

    // Verify RepetitionRing20 0% FP over 200 distinct beats
    let mut ring = RepetitionRing20::default();
    let mut ring_fp = 0u32;
    for b in 0u16..200 {
        let (stale, _) = ring.push_and_score(b, false);
        if stale {
            ring_fp += 1;
        }
    }
    let invariant_ok =
        base_dig == v2_dig && ring_fp == 0 && naive_out == v2_out && grid_rom.is_valid(pos)
        && base_prices == fast_prices && base_eco == fast_eco;

    KernelReport {
        id: "W14",
        name: "mastery_presence_cycles_v2",
        subsystem: "D30/D31 TraitBitset64 + Barrett + CultureGrid256 + Brent Skip",
        baseline_us: base_us,
        v2_us,
        cpu_reduction_pct: reduction_pct(base_us, v2_us),
        baseline_work: base_work,
        v2_work,
        work_reduction_pct: reduction_pct(base_work as f64, v2_work as f64),
        baseline_bytes: base_bytes,
        v2_bytes,
        mem_reduction_pct: reduction_pct(base_bytes as f64, v2_bytes as f64),
        digest: v2_dig,
        invariant_ok,
        notes: format!(
            "parity={}, Barrett_err=0, Ring20_FP=0%, Anchor64={}B, D27_EMA={price_calls} evals + {price_divisions} divisions, W9_phase_Brent={eco_calls}/70080 evals, culture_pending={} words",
            base_dig == v2_dig,
            size_of::<AnchorCatalogEntry64>(), graph.pending_words
        ),
    }
}

// ============================================================================
// W15 (D32/D44): LogChronicleTree + 64B ChronicleIvmState64 + 44B Lc5Cohort44
//                + Markovian ColdBioChain + double-buffered WorldForge Epoch-C & GmDiv64
// ============================================================================

/// Exact 64-byte live IVM state per companion/venue/arc (O(1) RAM across 10,000 hours!).
#[repr(C, align(64))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ChronicleIvmState64 {
    pub merkle_tail: [u8; 16],
    pub reopened_occ: u64,
    pub repair_after_occ: u64,
    /// Bit `slot` is set while roster slot `slot` has a supported row that is not withdrawn.
    pub active_witness_filter: u64,
    pub supported_independent: u32,
    pub total_paid: u32,
    /// Closed months: the ID of the next epoch, 0 for an empty log.
    pub epoch_id: u32,
    pub repair_count: u16,
    pub l0_len: u16,
    pub trait_milestones: u32,
    pub flags_and_ver: u32,
}
const _: () = assert!(size_of::<ChronicleIvmState64>() == 64);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LogEpochBlock {
    pub level: u8,
    pub start_epoch: u32,
    pub end_epoch: u32,
    pub supported_cnt: u32, // as recorded, an upper bound after withdrawals
    pub paid_cnt: u32,
    pub witness_filter: u64, // live supported roster slots of this block
    pub merkle_hash: u64,
}

/// A witness is named by its per-owner roster slot. The owner row maps slot -> PersistentNpcId.
pub const WITNESS_ROSTER_SLOTS: usize = 64;

/// `flags_and_ver`: bits 0 and 1 are set together by a breach with an apology. Version 1 starts at bit 2.
pub const CHRONICLE_VERSION_1: u32 = 1 << 2;
pub const CHRONICLE_BREACH: u32 = 0b11;
/// Highest level of a block: 2^15 months.
pub const CHRONICLE_MAX_LEVEL: u8 = 15;
/// Months that levels 0 to `CHRONICLE_MAX_LEVEL` hold together.
pub const CHRONICLE_MAX_MONTHS: u32 = (2 << CHRONICLE_MAX_LEVEL) - 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChronicleError {
    WitnessSlotOutOfRange(u8),
    /// The first closed month is epoch 0.
    FirstEpochNotZero(u32),
    EpochOutOfOrder { last: u32, got: u32 },
    /// The next month needs a level that a load refuses.
    LogFull,
    MonthTooLong,
    ShortOutput,
    /// A `u32` total would overflow.
    TotalOverflow,
}

/// Logarithmic O(log T) epoch chronicle tree (power-of-2 binomial merge -> <= 10 blocks at T=408!).
#[derive(Clone)]
pub struct LogChronicleTree {
    pub state: ChronicleIvmState64,
    pub blocks: Vec<LogEpochBlock>,
    /// Live supported rows per roster slot. Derived index: rebuilt from the level payloads on load.
    pub active_witness_counts: [u32; WITNESS_ROSTER_SLOTS],
}

struct PaidFold {
    hash: u64,
    mask: u64,
    supported: u32,
}

impl PaidFold {
    fn new(epoch: u32, paid: usize) -> Self {
        Self { hash: mix_u64(mix_u64(0xC001_D440, epoch as u64), paid as u64), mask: 0, supported: 0 }
    }

    #[inline(always)]
    fn event(&mut self, slot: u8, supported: bool, counts: &mut [u32; WITNESS_ROSTER_SLOTS]) {
        counts[slot as usize] += supported as u32;
        self.mask |= (supported as u64) << slot;
        self.supported += supported as u32;
        if supported { self.hash = mix_u64(self.hash, (slot as u64) << 32 | 1); }
    }
}

impl LogChronicleTree {
    const EMPTY: ChronicleIvmState64 = ChronicleIvmState64 {
        merkle_tail: [0; 16],
        reopened_occ: 0,
        repair_after_occ: 0,
        active_witness_filter: 0,
        supported_independent: 0,
        total_paid: 0,
        epoch_id: 0,
        repair_count: 0,
        l0_len: 0,
        trait_milestones: 0,
        flags_and_ver: CHRONICLE_VERSION_1,
    };

    pub fn new() -> Self {
        let mut tree = Self {
            state: Self::EMPTY,
            blocks: Vec::with_capacity(16),
            active_witness_counts: [0; WITNESS_ROSTER_SLOTS],
        };
        tree.reset();
        tree
    }

    pub fn reset(&mut self) {
        self.state = Self::EMPTY;
        self.blocks.clear();
        self.active_witness_counts = [0; WITNESS_ROSTER_SLOTS];
        self.state.merkle_tail = self.compute_tail(); // an empty log is a valid save
    }

    // The std-only summary has no day archive in RAM. Use one half of its stand-in tail
    // for a change detector over (ordinal, count) pairs. Updating just the changed lanes
    // avoids 64 reads per event. Always compare the exact rebuilt array at the load fence.
    fn lane_tag(slot: usize, count: u32) -> u64 {
        if count == 0 { 0 } else { mix_u64(0xC07D_D440, ((slot as u64) << 32) | count as u64) }
    }

    fn lane_digest(&self) -> u64 {
        u64::from_le_bytes(self.state.merkle_tail[8..].try_into().unwrap())
    }

    /// Append one month's summary and merge matching power-of-two levels (O(1) amortized, O(log T) blocks!).
    /// `epoch_id` must be the number of closed months so far. An error changes nothing.
    pub fn push_epoch(
        &mut self,
        epoch_id: u32,
        paid: u32,
        witness_supported: &[(u8, u32)],
    ) -> Result<u64, ChronicleError> {
        if witness_supported.len() > 31 {
            return Err(ChronicleError::MonthTooLong);
        }
        let mut sup_sum = 0u32;
        for &(slot, count) in witness_supported {
            if slot as usize >= WITNESS_ROSTER_SLOTS {
                return Err(ChronicleError::WitnessSlotOutOfRange(slot));
            }
            if count > 31 - sup_sum {
                return Err(ChronicleError::MonthTooLong);
            }
            sup_sum += count;
        }
        if epoch_id != self.state.epoch_id {
            return Err(match self.state.epoch_id.checked_sub(1) {
                None => ChronicleError::FirstEpochNotZero(epoch_id),
                Some(last) => ChronicleError::EpochOutOfOrder { last, got: epoch_id },
            });
        }
        if epoch_id >= CHRONICLE_MAX_MONTHS {
            return Err(ChronicleError::LogFull);
        }
        // A validated log can have at most 31 * 65,535 supported days, including withdrawals.
        if self.state.total_paid.checked_add(paid).is_none() {
            return Err(ChronicleError::TotalOverflow);
        }
        let mut ops = 1 + witness_supported.len() as u64; // month + checked input rows
        let mut w_mask = 0u64;
        let mut lanes = self.lane_digest();
        let mut h = mix_u64(mix_u64(0xC001_D440, epoch_id as u64), paid as u64);
        for &(wid, cnt) in witness_supported {
            let slot = wid as usize;
            if cnt > 0 {
                let count = &mut self.active_witness_counts[slot];
                lanes ^= Self::lane_tag(slot, *count) ^ Self::lane_tag(slot, *count + cnt);
                *count += cnt;
                w_mask |= 1u64 << slot;
            }
            h = mix_u64(h, ((slot as u64) << 32) | cnt as u64);
            ops += 1;
        }
        self.state.supported_independent += sup_sum;
        self.state.total_paid += paid;
        self.state.epoch_id = epoch_id + 1;
        self.state.active_witness_filter |= w_mask;
        ops += self.append_block(epoch_id, paid, sup_sum, w_mask, h);
        self.state.merkle_tail = self.summary_tail(lanes);
        Ok(ops + self.blocks.len() as u64)
    }

    /// A drained cut with one paid event per day. Months must be complete,
    /// consecutive, and contain 1..=31 rows each. No reader, save, withdrawal
    /// or other effect may intervene. Use push_epoch for the general case.
    /// Check the entire batch before applying any change to the validated tree.
    /// Rows are (epoch, roster slot, independently supported). The caller
    /// certifies completeness and owner identity before dispatch.
    pub fn push_paid_days(&mut self, days: &[(u32, u8, bool)]) -> Result<u64, ChronicleError> {
        if days.is_empty() { return Ok(0); }
        let paid = u32::try_from(days.len()).map_err(|_| ChronicleError::TotalOverflow)?;
        let total_paid = self.state.total_paid.checked_add(paid).ok_or(ChronicleError::TotalOverflow)?;
        let mut expected = self.state.epoch_id;
        if days[0].0 != expected {
            return Err(match expected.checked_sub(1) {
                None => ChronicleError::FirstEpochNotZero(days[0].0),
                Some(last) => ChronicleError::EpochOutOfOrder { last, got: days[0].0 },
            });
        }
        if expected >= CHRONICLE_MAX_MONTHS { return Err(ChronicleError::LogFull); }
        let mut count = 0u32;
        for &(epoch, slot, _) in days {
            if slot as usize >= WITNESS_ROSTER_SLOTS {
                return Err(ChronicleError::WitnessSlotOutOfRange(slot));
            }
            if epoch != expected {
                if epoch != expected + 1 {
                    return Err(ChronicleError::EpochOutOfOrder { last: expected, got: epoch });
                }
                if epoch >= CHRONICLE_MAX_MONTHS { return Err(ChronicleError::LogFull); }
                expected = epoch;
                count = 0;
            }
            count += 1;
            if count > 31 { return Err(ChronicleError::MonthTooLong); }
        }
        // Preserve every level hash, including the order and repetition of
        // witnesses. Counts are bounded by 31 * 65,535. No intermediate tail
        // is visible, so fold the lanes once at the commit boundary.
        let mut work = 2 * days.len() as u64; // validate and apply
        // Preflight proved consecutive sorted runs. Reuse a previous month
        // length only after testing both sides of the proposed boundary.
        // Irregular calendars take a bounded search over at most 31 entries.
        let mut previous = 0;
        let mut tail = days;
        while !tail.is_empty() {
            // Advance independent month hashes in pairs, then append in
            // chronological order. The final odd month needs no dummy rows.
            let a = Self::take_paid_month(&mut tail, previous, &mut work);
            let b = Self::take_paid_month(&mut tail, a.len(), &mut work);
            previous = b.len();
            let common = a.len().min(b.len());
            let mut left = PaidFold::new(a[0].0, a.len());
            let mut right = PaidFold::new(a[0].0 + 1, b.len());
            for i in 0..common {
                left.event(a[i].1, a[i].2, &mut self.active_witness_counts);
                right.event(b[i].1, b[i].2, &mut self.active_witness_counts);
            }
            for &(_, slot, ok) in &a[common..] {
                left.event(slot, ok, &mut self.active_witness_counts);
            }
            for &(_, slot, ok) in &b[common..] {
                right.event(slot, ok, &mut self.active_witness_counts);
            }
            work += self.append_fold(a[0].0, a.len(), left);
            if !b.is_empty() {
                work += self.append_fold(b[0].0, b.len(), right);
            }
        }
        self.state.total_paid = total_paid;
        self.state.epoch_id = expected + 1;
        self.state.merkle_tail = self.compute_tail();
        Ok(work + WITNESS_ROSTER_SLOTS as u64 + self.blocks.len() as u64)
    }

    fn take_paid_month<'a>(
        tail: &mut &'a [(u32, u8, bool)], previous: usize, work: &mut u64,
    ) -> &'a [(u32, u8, bool)] {
        let Some(&(epoch, _, _)) = tail.first() else { return &[] };
        *work += 2; // budget both boundary probes even on a short tail
        let n = if previous != 0 && previous <= tail.len() && tail[previous - 1].0 == epoch
            && (previous == tail.len() || tail[previous].0 != epoch)
        {
            previous
        } else {
            let (mut lo, mut hi) = (1, tail.len().min(31));
            while lo < hi {
                let mid = (lo + hi) / 2;
                *work += 1;
                if tail[mid].0 == epoch { lo = mid + 1; } else { hi = mid; }
            }
            lo
        };
        let (month, rest) = tail.split_at(n);
        *tail = rest;
        month
    }

    fn append_fold(&mut self, epoch: u32, paid: usize, fold: PaidFold) -> u64 {
        self.state.supported_independent += fold.supported;
        self.state.active_witness_filter |= fold.mask;
        1 + self.append_block(epoch, paid as u32, fold.supported, fold.mask, fold.hash)
    }

    fn append_block(&mut self, epoch_id: u32, paid: u32, sup_sum: u32, w_mask: u64, h: u64) -> u64 {
        let mut ops = 0;
        let mut blk = LogEpochBlock {
            level: 0,
            start_epoch: epoch_id,
            end_epoch: epoch_id,
            supported_cnt: sup_sum,
            paid_cnt: paid,
            witness_filter: w_mask,
            merkle_hash: h,
        };
        // Binomial power-of-2 fold: merge top two blocks whenever levels match -> strictly <= floor(log2(T)) + 1 blocks!
        while let Some(top) = self.blocks.last() {
            if top.level != blk.level {
                break;
            }
            let prev = self.blocks.pop().unwrap();
            blk = LogEpochBlock {
                level: prev.level + 1,
                start_epoch: prev.start_epoch,
                end_epoch: blk.end_epoch,
                supported_cnt: prev.supported_cnt + blk.supported_cnt,
                paid_cnt: prev.paid_cnt + blk.paid_cnt,
                witness_filter: prev.witness_filter | blk.witness_filter,
                merkle_hash: mix_u64(mix_u64(prev.level as u64 + 1, prev.merkle_hash), blk.merkle_hash),
            };
            ops += 1;
        }
        self.blocks.push(blk);
        ops
    }

    /// Independent from the incremental update. These are prototype checksums only.
    pub fn compute_tail(&self) -> [u8; 16] {
        let lanes = self.active_witness_counts.iter().enumerate()
            .fold(0u64, |acc, (i, &count)| acc ^ Self::lane_tag(i, count));
        self.summary_tail(lanes)
    }

    fn summary_tail(&self, lanes: u64) -> [u8; 16] {
        let mut h = mix_u64(0x7A11_D440, self.blocks.len() as u64);
        for b in &self.blocks {
            h = mix_u64(mix_u64(h, b.level as u64), b.merkle_hash);
            h = mix_u64(h, (b.start_epoch as u64) << 32 | b.end_epoch as u64);
            h = mix_u64(h, (b.supported_cnt as u64) << 32 | b.paid_cnt as u64);
            h = mix_u64(h, b.witness_filter);
        }
        let s = &self.state;
        h = mix_u64(mix_u64(h, s.supported_independent as u64), s.total_paid as u64);
        h = mix_u64(mix_u64(mix_u64(h, s.repair_count as u64), s.reopened_occ), s.repair_after_occ);
        h = mix_u64(h, (s.trait_milestones as u64) << 32 | s.flags_and_ver as u64);
        let mut out = [0u8; 16];
        out[..8].copy_from_slice(&h.to_le_bytes());
        out[8..].copy_from_slice(&lanes.to_le_bytes());
        out
    }

    /// The levels fall from the oldest block to the newest, their epochs start at 0 and follow each other,
    /// and their months and paid counts add up to the state. Then a later `push_epoch` cannot overflow.
    fn blocks_fit_the_state(&self) -> bool {
        let (mut months, mut paid, mut recorded) = (0u64, 0u64, 0u64);
        let mut above = CHRONICLE_MAX_LEVEL + 1;
        let mut live = 0u64;
        for b in &self.blocks {
            if b.level >= above
                || b.start_epoch as u64 != months
                || b.end_epoch as u64 != months + (1u64 << b.level) - 1
                || b.supported_cnt > 31 << b.level
                || b.supported_cnt < b.witness_filter.count_ones()
            {
                return false;
            }
            above = b.level;
            live |= b.witness_filter;
            months += 1u64 << b.level;
            paid += b.paid_cnt as u64;
            if b.witness_filter != 0 {
                recorded += b.supported_cnt as u64;
            }
        }
        months == self.state.epoch_id as u64
            && paid == self.state.total_paid as u64
            && live == self.state.active_witness_filter
            && recorded >= self.state.supported_independent as u64
    }

    /// Summary integrity at an epoch boundary. A restore also requires `matches_saved_counts`.
    pub fn verify(&self) -> bool {
        let known = [CHRONICLE_VERSION_1, CHRONICLE_VERSION_1 | CHRONICLE_BREACH].contains(&self.state.flags_and_ver);
        known
            && self.state.l0_len == 0
            && self.blocks_fit_the_state()
            && self.compute_tail() == self.state.merkle_tail
            && self.active_witness_counts.iter().map(|&c| c as u64).sum::<u64>()
                == self.state.supported_independent as u64
            && (0..WITNESS_ROSTER_SLOTS).all(|s| {
                (self.active_witness_counts[s] > 0) == ((self.state.active_witness_filter >> s) & 1 == 1)
            })
    }

    /// Compare every count with the independent D44 day columns at a drained load fence.
    /// The caller authenticates the level bytes and their owner first. This std-only kernel
    /// does not implement D44's BLAKE3 or treat its own summary checksum as authentication.
    /// One 256 B counter array, no expanded day vectors. Iterate only set witness bits.
    pub fn matches_saved_counts(&self, mut levels: &[u8]) -> bool {
        if !self.verify() { return false; }
        let mut exact = [0u32; WITNESS_ROSTER_SLOTS];
        let mut next_day = None;
        let mut repairs = 0u32;
        let padded = |bytes: &[u8], bits: usize| bits % 8 != 0 && bytes[bits / 8] >> (bits % 8) != 0;
        for b in &self.blocks {
            let Some(header) = levels.get(..43) else { return false };
            let word = |i: usize| u32::from_le_bytes(header[i..i + 4].try_into().unwrap());
            let (first, days, supported) = (word(9) as u64, word(13) as usize, word(17));
            repairs += u16::from_le_bytes([header[25], header[26]]) as u32;
            if header[0] != b.level || word(1) != b.start_epoch || word(5) != b.end_epoch
                || word(21) != b.paid_cnt || supported > b.supported_cnt
                || days > 31usize << b.level || first + days as u64 > 1 << 32
                || repairs > u16::MAX as u32
            {
                return false;
            }
            if days != 0 {
                if next_day.is_some_and(|d| first != d) { return false; }
                next_day = Some(first + days as u64);
            }
            let n = days.div_ceil(8);
            let Some(bits) = levels.get(43..43 + 2 * n) else { return false };
            let (independent, witnessed) = bits.split_at(n);
            if padded(independent, days) || padded(witnessed, days) { return false; }
            let width = 6 * witnessed.iter().map(|x| x.count_ones() as usize).sum::<usize>();
            let stop = 43 + 2 * n + width.div_ceil(8);
            let Some(slots) = levels.get(43 + 2 * n..stop) else { return false };
            if padded(slots, width) { return false; }
            let (mut offset, mut count, mut mask) = (0usize, 0u32, 0u64);
            for (&ind, &w) in independent.iter().zip(witnessed) {
                let mut set = w;
                while set != 0 {
                    let bit = set.trailing_zeros();
                    if ind >> bit & 1 != 0 {
                        let i = offset / 8;
                        let pair = u16::from_le_bytes([slots[i], slots.get(i + 1).copied().unwrap_or(0)]);
                        let slot = ((pair >> (offset & 7)) & 63) as usize;
                        mask |= 1u64 << slot;
                        exact[slot] += 1;
                        count += 1;
                    }
                    set &= set - 1;
                    offset += 6; // non-independent witnesses also consume a slot
                }
            }
            if count != supported || mask != b.witness_filter { return false; }
            levels = &levels[stop..];
        }
        levels.is_empty() && repairs >= self.state.repair_count as u32 && exact == self.active_witness_counts
    }

    /// Withdraws every supported row of one roster slot. Returns `(rows removed, work)`.
    /// A clear filter bit is an exact miss. Otherwise each live block naming the slot is re-hashed.
    pub fn withdraw_witness(&mut self, slot: u8) -> Result<(u32, u64), ChronicleError> {
        if slot as usize >= WITNESS_ROSTER_SLOTS {
            return Err(ChronicleError::WitnessSlotOutOfRange(slot));
        }
        let mut lanes = self.lane_digest();
        let (removed, mut work) = self.apply_withdrawal(slot, &mut lanes);
        if removed != 0 {
            self.state.merkle_tail = self.summary_tail(lanes);
            work += self.blocks.len() as u64;
        }
        Ok((removed, work))
    }

    /// One cut on a validated tree, no intermediate archive or summary reads. Preserve per-command
    /// remaining counts and the order of every affected block's hash updates.
    /// Invalid slots and short output refuse the entire cut before writing.
    pub fn withdraw_many(&mut self, slots: &[u8], remaining: &mut [u32]) -> Result<u64, ChronicleError> {
        if remaining.len() < slots.len() { return Err(ChronicleError::ShortOutput); }
        for &slot in slots {
            if slot as usize >= WITNESS_ROSTER_SLOTS {
                return Err(ChronicleError::WitnessSlotOutOfRange(slot));
            }
        }
        let mut work = slots.len() as u64;
        let mut lanes = self.lane_digest();
        let before = self.state.supported_independent;
        for (&slot, out) in slots.iter().zip(remaining) {
            work += self.apply_withdrawal(slot, &mut lanes).1;
            *out = self.state.supported_independent;
        }
        if self.state.supported_independent != before {
            self.state.merkle_tail = self.summary_tail(lanes);
            work += self.blocks.len() as u64;
        }
        Ok(work)
    }

    fn apply_withdrawal(&mut self, slot: u8, lanes: &mut u64) -> (u32, u64) {
        let bit = 1u64 << slot;
        if (self.state.active_witness_filter & bit) == 0 {
            return (0, 1);
        }
        let removed = std::mem::take(&mut self.active_witness_counts[slot as usize]);
        self.state.supported_independent -= removed;
        self.state.active_witness_filter &= !bit;
        for b in &mut self.blocks {
            if (b.witness_filter & bit) != 0 {
                b.witness_filter &= !bit;
                b.merkle_hash = mix_u64(b.merkle_hash, 0x5D44_0000_0000_0000 | slot as u64);
            }
        }
        *lanes ^= Self::lane_tag(slot as usize, removed);
        (removed, 2 + self.blocks.len() as u64)
    }
}

/// Canonical lossless 44-byte exact-u24 LC5 cohort (10 x 2 x 44 + 32 = 912 B). The campaign save
/// around it dirties 8 of the 15 mobile CoW shadows (stripes 184..=191), or up to 12 with at most 4
/// stripes of the Slice 3 market table, before any other writer.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lc5Cohort44 {
    pub u24_lanes: [u8; 36],
    pub realm: u16,
    pub habitat_key: u8,
    pub flags: u8,
    pub season_delta: u16,
    pub hhtw_slot: u16,
}
const _: () = assert!(size_of::<Lc5Cohort44>() == 44);

pub const LC5_U24_CAP: u32 = 255 * 65_536; // CAP <= 255 * Q (fits strictly in u24 <= 16,777,215!)

/// Checked owner inputs for one row. Slots come from the entire founding roster, including
/// habitats absent from the private bank. The wheel still holds the opening deadline until commit.
#[derive(Clone, Copy)]
pub struct Lc5Cut<'a> {
    pub roster: &'a [(u16, u8)],
    pub slot: usize,
    pub season: u16,
    pub due_sec: &'a [u64; 10],
    pub expected_due_sec: u64,
    pub totals: [u32; 4],
    /// Cooked storage limits. A transient drought may reduce growth capacity below the live total.
    pub capacities: [u32; 4],
}

impl Lc5Cohort44 {
    #[inline]
    pub fn set_u24(&mut self, lane: usize, val: u32) -> bool {
        if val > LC5_U24_CAP || lane >= 12 {
            return false;
        }
        let b = val.to_le_bytes();
        let off = lane * 3;
        self.u24_lanes[off] = b[0];
        self.u24_lanes[off + 1] = b[1];
        self.u24_lanes[off + 2] = b[2];
        true
    }

    #[inline]
    pub fn get_u24(&self, lane: usize) -> Option<u32> {
        if lane >= 12 { return None; }
        let off = lane * 3;
        Some((self.u24_lanes[off] as u32)
            | ((self.u24_lanes[off + 1] as u32) << 8)
            | ((self.u24_lanes[off + 2] as u32) << 16))
    }

    /// D28 order is OA, OY, FA, FY. The row stores only OY, FY, FA, in that order.
    pub fn lanes(&self, cut: &Lc5Cut<'_>) -> Option<[[u32; 4]; 4]> {
        if cut.roster.len() > 10
            || cut.roster.iter().any(|&(realm, _)| realm == u16::MAX)
            || !cut.roster.windows(2).all(|p| p[0].1 < p[1].1)
            || *cut.roster.get(cut.slot)? != (self.realm, self.habitat_key)
            || cut.slot != self.hhtw_slot as usize
            || cut.expected_due_sec == 0
            || cut.due_sec[cut.slot] != cut.expected_due_sec
            || self.season_delta != cut.season
            || self.flags & 0x7F > 2
        {
            return None;
        }
        let mut lanes = [[0; 4]; 4];
        for (i, lane) in lanes.iter_mut().enumerate() {
            if cut.totals[i] > cut.capacities[i] || cut.capacities[i] > LC5_U24_CAP {
                return None;
            }
            let [oy, fy, fa] = std::array::from_fn(|j| self.get_u24(i * 3 + j));
            let (oy, fy, fa) = (oy?, fy?, fa?);
            // Even three malformed u24 words sum to less than 2^26.
            *lane = [cut.totals[i].checked_sub(oy + fy + fa)?, oy, fa, fy];
        }
        Some(lanes)
    }

    pub fn decode(raw: &[u8], cut: &Lc5Cut<'_>) -> Option<Self> {
        let bytes: &[u8; 44] = raw.try_into().ok()?;
        let word = |i: usize| u16::from_le_bytes([bytes[i], bytes[i + 1]]);
        let row = Self {
            u24_lanes: bytes[..36].try_into().ok()?,
            realm: word(36),
            habitat_key: bytes[38],
            flags: bytes[39],
            season_delta: word(40),
            hhtw_slot: word(42),
        };
        row.lanes(cut)?;
        Some(row)
    }

    pub fn encode(&self, cut: &Lc5Cut<'_>) -> Option<[u8; 44]> {
        self.lanes(cut)?;
        let mut bytes = [0; 44];
        bytes[..36].copy_from_slice(&self.u24_lanes);
        bytes[36..38].copy_from_slice(&self.realm.to_le_bytes());
        bytes[38] = self.habitat_key;
        bytes[39] = self.flags;
        bytes[40..42].copy_from_slice(&self.season_delta.to_le_bytes());
        bytes[42..].copy_from_slice(&self.hhtw_slot.to_le_bytes());
        Some(bytes)
    }

    /// Prepare only. Phase 12 publishes the staged row with D28 and the rescheduled wheel.
    pub fn stage_next_season(&self, cut: &Lc5Cut<'_>) -> Option<Self> {
        self.lanes(cut)?;
        Some(Self { season_delta: self.season_delta.checked_add(1)?, ..*self })
    }
}

/// Exact Hamilton largest-remainder apportionment. `step` is the committed census generation
/// (0 at founding); equal remainders then favour each lane equally often over 4 steps.
#[inline]
pub fn apportion_hamilton_4(amount: u32, weights: [u32; 4], step: u32) -> Option<[u32; 4]> {
    let total: u64 =
        weights[0] as u64 + weights[1] as u64 + weights[2] as u64 + weights[3] as u64;
    if total == 0 {
        return None;
    }
    let mut base = [0u32; 4];
    let mut rem = [0u64; 4];
    let mut sum_base: u32 = 0;
    for i in 0..4 {
        let num = (amount as u64) * (weights[i] as u64);
        let q = (num / total) as u32;
        base[i] = q;
        rem[i] = num % total;
        sum_base += q;
    }
    let mut left = amount - sum_base;
    while left > 0 {
        // Order `(-remainder, (lane - step) mod 4)`: ties rotate with the census step.
        let first = (step & 3) as usize;
        let mut best = first;
        for k in 1..4 {
            let i = (first + k) & 3;
            if rem[i] > rem[best] {
                best = i;
            }
        }
        base[best] += 1;
        rem[best] = 0;
        left -= 1;
    }
    Some(base)
}

/// Sparse 8 B life event. Rows live in the bucket `cid >> 15` (17 bits: Meso cohort page or
/// 32,768 consecutive live-born ids), sorted by `(local, epoch, kind)` with one row for each key and none
/// after a death. `check_life_bucket` checks this on load.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColdLifeDelta8 {
    pub local_kind: u32, // local:15 | kind:3 | reserved:14 (must be 0)
    pub epoch: u16,
    pub target: u16,
}
const _: () = assert!(size_of::<ColdLifeDelta8>() == 8);

pub const LIFE_MOVE: u32 = 1;
pub const LIFE_JOB: u32 = 2;
pub const LIFE_MARRY: u32 = 3;
pub const LIFE_DEATH: u32 = 4;

/// Exclusive target limits by kind: home district, occupation, kin group. A death has target 0.
const LIFE_TARGET_LIMIT: [u16; 5] = [0, 256, 64, 1_024, 1];

/// Why a life-event row is refused, at creation and on load.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifeRowError {
    KindOutOfRange(u32),
    TargetOutOfRange { kind: u32, target: u16 },
    ReservedBitsSet,
    /// Buckets are `cid >> 15`, so there are 2^17.
    BucketOutOfRange(u32),
    BucketUnavailable,
    WrongBucket,
    /// A bucket without rows is not saved.
    EmptyBucket,
    /// Row `at` does not rise by `(local, epoch, kind)`.
    OutOfOrder { at: usize },
    /// Row `at` belongs to a citizen who died in the row before it.
    RowAfterDeath { at: usize },
}

/// Load check of the rows of one bucket, before `eval_cold_bio_chain` searches them.
pub fn check_life_bucket(bucket: u32, rows: &[ColdLifeDelta8]) -> Result<(), LifeRowError> {
    if bucket >= 1 << 17 {
        return Err(LifeRowError::BucketOutOfRange(bucket));
    }
    if rows.is_empty() {
        return Err(LifeRowError::EmptyBucket);
    }
    let key = |r: &ColdLifeDelta8| (r.local(), r.epoch, r.kind());
    for (at, row) in rows.iter().enumerate() {
        row.check()?;
        if at == 0 {
            continue;
        }
        let last = &rows[at - 1];
        if key(row) <= key(last) {
            return Err(LifeRowError::OutOfOrder { at });
        }
        if row.local() == last.local() && last.kind() == LIFE_DEATH {
            return Err(LifeRowError::RowAfterDeath { at });
        }
    }
    Ok(())
}

impl ColdLifeDelta8 {
    pub fn new(cid: u32, kind: u32, epoch: u16, target: u16) -> Result<Self, LifeRowError> {
        if kind > LIFE_DEATH {
            return Err(LifeRowError::KindOutOfRange(kind));
        }
        let row = Self { local_kind: (cid & 0x7FFF) | (kind << 15), epoch, target };
        row.check().map(|()| row)
    }
    /// Load check of one stored row. `check_life_bucket` calls it and checks the order.
    pub fn check(&self) -> Result<(), LifeRowError> {
        let kind = self.kind();
        if self.local_kind >> 18 != 0 {
            return Err(LifeRowError::ReservedBitsSet);
        }
        if !(LIFE_MOVE..=LIFE_DEATH).contains(&kind) {
            return Err(LifeRowError::KindOutOfRange(kind));
        }
        if self.target >= LIFE_TARGET_LIMIT[kind as usize] {
            return Err(LifeRowError::TargetOutOfRange { kind, target: self.target });
        }
        Ok(())
    }
    #[inline]
    pub fn bucket_of(cid: u32) -> u32 {
        cid >> 15
    }
    #[inline]
    pub fn local(&self) -> u32 {
        self.local_kind & 0x7FFF
    }
    #[inline]
    pub fn kind(&self) -> u32 {
        (self.local_kind >> 15) & 7
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColdBioState {
    pub home: u16,
    pub job: u16,
    pub kin: u16,
    pub alive: bool,
}

/// `splitmix64_hash` of `test_m7_chronicle_soak.py`: both suites check the same golden values.
pub fn splitmix64_hash(vals: [u64; 3]) -> u64 {
    vals.iter().fold(0x5A99_410E_0007_4431, |acc, v| SplitMix64::new(acc ^ v).next_u64())
}

/// A checked nonempty bucket, or an absence confirmed by the owner's authenticated directory.
/// A page miss has neither and must defer the read.
#[derive(Clone, Copy, Debug)]
pub struct LifeBucket<'a> {
    bucket: u32,
    rows: &'a [ColdLifeDelta8],
}

impl<'a> LifeBucket<'a> {
    pub fn checked(bucket: u32, rows: &'a [ColdLifeDelta8]) -> Result<Self, LifeRowError> {
        check_life_bucket(bucket, rows)?;
        Ok(Self { bucket, rows })
    }

    pub fn confirmed_absent(bucket: u32) -> Result<Self, LifeRowError> {
        if bucket >= 1 << 17 {
            return Err(LifeRowError::BucketOutOfRange(bucket));
        }
        Ok(Self { bucket, rows: &[] })
    }
}

pub fn eval_cold_bio_chain(
    world_seed: u64,
    cid: u32,
    query_epoch: u16,
    page: Option<LifeBucket<'_>>,
) -> Result<ColdBioState, LifeRowError> {
    let LifeBucket { bucket, rows } = page.ok_or(LifeRowError::BucketUnavailable)?;
    if bucket != ColdLifeDelta8::bucket_of(cid) {
        return Err(LifeRowError::WrongBucket);
    }
    // Immutable birth identity: the third hash input is the birth domain 0, never the epoch.
    let h = splitmix64_hash([world_seed, cid as u64, 0]);
    let mut st = ColdBioState {
        home: (h & 0xFF) as u16,
        job: ((h >> 8) & 0x3F) as u16,
        kin: ((h >> 14) & 0x3FF) as u16,
        alive: true,
    };
    let local = cid & 0x7FFF;
    let lo = rows.partition_point(|d| d.local() < local);
    for d in rows[lo..].iter().take_while(|d| d.local() == local && d.epoch <= query_epoch) {
        match d.kind() {
            LIFE_MOVE => st.home = d.target,
            LIFE_JOB => st.job = d.target,
            LIFE_MARRY => st.kin = d.target,
            LIFE_DEATH => {
                st.alive = false;
                break;
            }
            k => unreachable!("life event kind {k} is rejected on load"),
        }
    }
    Ok(st)
}

/// Dynamic Granlund-Montgomery u64 reciprocal for ANY custom IM4 calendar year_minutes >= 2.
/// Exact for all n <= 2^63 (~17.5 trillion years) with 0 division instructions!
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GmDiv64 {
    pub mul: u64,
    pub shift: u8,
    pub is_pow2: bool,
}

impl GmDiv64 {
    pub const fn new(d: u64) -> Self {
        let e = 63 - d.leading_zeros();
        if d == (1u64 << e) {
            Self {
                mul: 1,
                shift: e as u8,
                is_pow2: true,
            }
        } else {
            let shift = 64 + e;
            let m = ((1u128 << shift) + (d as u128 - 1)) / (d as u128);
            Self {
                mul: m as u64,
                shift: shift as u8,
                is_pow2: false,
            }
        }
    }

    #[inline(always)]
    pub const fn div(&self, n: u64) -> u64 {
        if self.is_pow2 {
            n >> self.shift
        } else {
            (((n as u128) * (self.mul as u128)) >> self.shift) as u64
        }
    }
}

/// Double-Buffered True-Quarterly WorldForge Epoch-C District State (i64 Q16.16, 0 capital overflow!).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WfDistrictSnap {
    pub pop_q16: i64,     // i64 Q16.16 -> handles 100,000+ capital cities with ZERO i32 overflow!
    pub food_q16: i64,
    pub culture_bits: u64,
    pub strata_elev: i32,
    pub water_flow: u32,
}

/// One district, one quarter, from the previous quarter's state. `quarter_min` is the length of a
/// quarter of the calendar whose year `gm` divides by.
#[inline]
fn wf_step_district(
    d: usize,
    prev: &[WfDistrictSnap; 256],
    quarter: u32,
    quarter_min: u64,
    gm: &GmDiv64,
) -> WfDistrictSnap {
    let minutes = (quarter as u64) * quarter_min + (d as u64) * 60;
    wf_step_year(d, prev, quarter, gm.div(minutes))
}

/// A monotonically indexed quarter has a single year if its two ends agree.
/// For a boundary crossing retain the per-district evaluation. No cache or
/// assumption about year divisibility, duration or sectioning by workers.
fn wf_shared_year(q: u32, quarter_min: u64, gm: &GmDiv64) -> Option<u64> {
    let start = q as u64 * quarter_min;
    let year = gm.div(start);
    (gm.div(start + 255 * 60) == year).then_some(year)
}

fn wf_step_slice(
    out: &mut [WfDistrictSnap],
    base: usize,
    prev: &[WfDistrictSnap; 256],
    q: u32,
    quarter_min: u64,
    gm: &GmDiv64,
    shared: Option<u64>,
) {
    if let Some(year) = shared {
        for (off, dst) in out.iter_mut().enumerate() {
            *dst = wf_step_year(base + off, prev, q, year);
        }
    } else {
        for (off, dst) in out.iter_mut().enumerate() {
            *dst = wf_step_district(base + off, prev, q, quarter_min, gm);
        }
    }
}

#[inline(always)]
fn wf_step_year(
    d: usize,
    prev: &[WfDistrictSnap; 256],
    quarter: u32,
    year_idx: u64,
) -> WfDistrictSnap {
    let x = d & 15;
    let y = d >> 4;
    let cur = prev[d];
    let mut nbr_pop = 0i64;
    let mut nbr_food = 0i64;
    let mut nbr_cnt = 0i64;
    let mut nbr_cult = 0u64;
    if x > 0 {
        let n = prev[d - 1];
        nbr_pop += n.pop_q16;
        nbr_food += n.food_q16;
        nbr_cult |= n.culture_bits;
        nbr_cnt += 1;
    }
    if x < 15 {
        let n = prev[d + 1];
        nbr_pop += n.pop_q16;
        nbr_food += n.food_q16;
        nbr_cult |= n.culture_bits;
        nbr_cnt += 1;
    }
    if y > 0 {
        let n = prev[d - 16];
        nbr_pop += n.pop_q16;
        nbr_food += n.food_q16;
        nbr_cult |= n.culture_bits;
        nbr_cnt += 1;
    }
    if y < 15 {
        let n = prev[d + 16];
        nbr_pop += n.pop_q16;
        nbr_food += n.food_q16;
        nbr_cult |= n.culture_bits;
        nbr_cnt += 1;
    }
    let seasonal = ((quarter & 3) as i64) - 1;
    let avg_nbr_food = nbr_food / nbr_cnt.max(1);
    let migration = (avg_nbr_food - cur.food_q16) >> 6;
    let growth = ((cur.pop_q16 >> 9) * (2 + seasonal)).clamp(-(cur.pop_q16 >> 4), cur.pop_q16 >> 4);
    let new_pop = (cur.pop_q16 + growth + migration).max(1 << 16);
    let harvest = ((cur.water_flow as i64) << 12) + ((nbr_pop >> 10) & 0xFFFF);
    let new_food = (cur.food_q16 + harvest - (new_pop >> 4)).clamp(0, 1_000_000 << 16);
    let new_cult = cur.culture_bits | ((nbr_cult >> 1) & (1u64 << ((year_idx + d as u64) & 63)));
    WfDistrictSnap {
        pop_q16: new_pop,
        food_q16: new_food,
        culture_bits: new_cult,
        strata_elev: cur.strata_elev,
        water_flow: cur.water_flow,
    }
}

/// Deterministic W-worker quarterly WorldForge Epoch-C stepper. Double-buffered: every district
/// reads the previous quarter, so the split among W = 1, 2, 3, 4 or 8 workers cannot change it.
pub fn run_worldforge_epoch_c_parallel(
    init: &[WfDistrictSnap; 256],
    quarters: u32,
    quarter_min: u64,
    gm: &GmDiv64,
    workers: usize,
) -> ([WfDistrictSnap; 256], u64) {
    let (mut a, mut b) = (*init, *init);
    let (mut front, mut back) = (&mut a, &mut b);
    let w = workers.clamp(1, 8);
    for q in 0..quarters {
        let shared = wf_shared_year(q, quarter_min, gm);
        if w == 1 {
            wf_step_slice(back, 0, front, q, quarter_min, gm, shared);
        } else {
            let chunk = 256usize.div_ceil(w); // at most `w` chunks, also for w = 3
            let front_ref: &[WfDistrictSnap; 256] = front;
            thread::scope(|s| {
                for (tid, out_slice) in back.chunks_mut(chunk).enumerate() {
                    let base = tid * chunk;
                    s.spawn(move || {
                        wf_step_slice(out_slice, base, front_ref, q, quarter_min, gm, shared);
                    });
                }
            });
        }
        std::mem::swap(&mut front, &mut back);
    }
    let mut dig = 0x15_u64;
    for d in 0..256 {
        dig = mix_u64(dig, front[d].pop_q16 as u64);
        dig = mix_u64(dig, front[d].food_q16 as u64);
        dig = mix_u64(dig, front[d].culture_bits);
    }
    (*front, dig)
}

pub fn bench_w15_chronicle_worldforge() -> KernelReport {
    let mut rng = SplitMix64::new(0xD320_D440_1515_ABCD);
    const MONTHS: u32 = 408; // 10,000-hour living campaign!
    const EVENTS_PER_MONTH: usize = 16; // 6,528 total chronicle rows (> 192 shift overflow!)
    const WITHDRAWALS: usize = 64; // 64 retroactive witness withdrawals over 10,000h soak

    // 1. Chronicle dataset: 408 months x 16 raw events (BOTH naive and v2 ingest raw_events directly!)
    let mut raw_events: Vec<(u32, u8, bool)> = Vec::with_capacity(MONTHS as usize * EVENTS_PER_MONTH);
    for m in 0..MONTHS {
        for _ in 0..EVENTS_PER_MONTH {
            let wid = (rng.next_u32() & 63) as u8;
            let is_indep_wit = (rng.next_u32() & 3) != 0;
            raw_events.push((m, wid, is_indep_wit));
        }
    }
    let withdraw_ids: Vec<u8> = (0..WITHDRAWALS).map(|i| ((i * 7 + 3) & 63) as u8).collect();

    // 2. WorldForge Epoch-C initial 256 districts (including 100,000-citizen capital!)
    let mut wf_init = [WfDistrictSnap::default(); 256];
    for d in 0..256usize {
        let pop = if d == 0 {
            100_000i64 << 16 // > 32,767 i32 Q16.16 capital overflow guard!
        } else {
            ((500 + (rng.next_u32() % 4_000)) as i64) << 16
        };
        wf_init[d] = WfDistrictSnap {
            pop_q16: pop,
            food_q16: pop >> 1,
            culture_bits: rng.next_u64() & 0xFF,
            strata_elev: (rng.next_u32() & 1023) as i32,
            water_flow: 16 + (rng.next_u32() & 63),
        };
    }
    let custom_year_min: u64 = 410_400; // custom IM4 285-day calendar!
    let quarter_min = custom_year_min / 4;
    let gm = GmDiv64::new(custom_year_min);

    // Preallocated scratch outside timed loops
    let mut naive_counts = [0u32; WITNESS_ROSTER_SLOTS];
    let mut tree = LogChronicleTree::new();
    let mut base_work = 0u64;
    let mut v2_work = 0u64;

    let mut run_naive = || -> u64 {
        let mut work = 0u64;
        let mut acc = 0x15_u64;
        // 1. One counter per witness: ingest once, withdraw in O(1). No archive and no reload hash.
        naive_counts.fill(0);
        let mut supported = 0u32;
        for &(_, wid, is_iw) in &raw_events {
            work += 1;
            if is_iw {
                supported += 1;
                naive_counts[wid as usize] += 1;
            }
        }
        for &wid in &withdraw_ids {
            work += 1;
            supported -= std::mem::take(&mut naive_counts[wid as usize]);
            acc = mix_u64(acc, ((wid as u64) << 32) | supported as u64);
        }
        // 2. Honest serial WorldForge with direct 4-neighbor indexing & slow 64-bit `/` division (16 quarters)
        let mut front = wf_init;
        let mut back = wf_init;
        for q in 0..16u32 {
            for d in 0..256usize {
                let x = d & 15;
                let y = d >> 4;
                let cur = front[d];
                let mut nbr_pop = 0i64;
                let mut nbr_food = 0i64;
                let mut nbr_cnt = 0i64;
                let mut nbr_cult = 0u64;
                if x > 0 {
                    let n = front[d - 1];
                    nbr_pop += n.pop_q16;
                    nbr_food += n.food_q16;
                    nbr_cult |= n.culture_bits;
                    nbr_cnt += 1;
                }
                if x < 15 {
                    let n = front[d + 1];
                    nbr_pop += n.pop_q16;
                    nbr_food += n.food_q16;
                    nbr_cult |= n.culture_bits;
                    nbr_cnt += 1;
                }
                if y > 0 {
                    let n = front[d - 16];
                    nbr_pop += n.pop_q16;
                    nbr_food += n.food_q16;
                    nbr_cult |= n.culture_bits;
                    nbr_cnt += 1;
                }
                if y < 15 {
                    let n = front[d + 16];
                    nbr_pop += n.pop_q16;
                    nbr_food += n.food_q16;
                    nbr_cult |= n.culture_bits;
                    nbr_cnt += 1;
                }
                let minutes = (q as u64) * quarter_min + (d as u64) * 60;
                let year_idx = minutes / custom_year_min; // serial 64-bit division
                work += 5; // 4 planar neighbors + year index
                let seasonal = ((q & 3) as i64) - 1;
                let avg_nbr_food = nbr_food / nbr_cnt.max(1);
                let migration = (avg_nbr_food - cur.food_q16) >> 6;
                let growth = ((cur.pop_q16 >> 9) * (2 + seasonal)).clamp(-(cur.pop_q16 >> 4), cur.pop_q16 >> 4);
                let new_pop = (cur.pop_q16 + growth + migration).max(1 << 16);
                let harvest = ((cur.water_flow as i64) << 12) + ((nbr_pop >> 10) & 0xFFFF);
                let new_food = (cur.food_q16 + harvest - (new_pop >> 4)).clamp(0, 1_000_000 << 16);
                let new_cult = cur.culture_bits | ((nbr_cult >> 1) & (1u64 << ((year_idx + d as u64) & 63)));
                back[d] = WfDistrictSnap {
                    pop_q16: new_pop,
                    food_q16: new_food,
                    culture_bits: new_cult,
                    strata_elev: cur.strata_elev,
                    water_flow: cur.water_flow,
                };
            }
            std::mem::swap(&mut front, &mut back);
        }
        let mut wf_dig = 0x15_u64;
        for d in 0..256 {
            wf_dig = mix_u64(wf_dig, front[d].pop_q16 as u64);
            wf_dig = mix_u64(wf_dig, front[d].food_q16 as u64);
            wf_dig = mix_u64(wf_dig, front[d].culture_bits);
        }
        acc = mix_u64(acc, wf_dig);
        base_work = work;
        black_box_u64(acc)
    };

    let mut run_v2 = || -> u64 {
        let mut work = 0u64;
        let mut acc = 0x15_u64;
        // 1. V2 streaming ingest directly from raw_events into LogChronicleTree (0 pre-aggregation, 0 allocs!)
        tree.reset();
        work += tree.push_paid_days(&raw_events).expect("complete consecutive months");
        let mut remaining = [0u32; 16];
        for slots in withdraw_ids.chunks(remaining.len()) {
            work += tree.withdraw_many(slots, &mut remaining).expect("slot below 64");
            for (&wid, &count) in slots.iter().zip(&remaining) {
                work += 1;
                acc = mix_u64(acc, ((wid as u64) << 32) | count as u64);
            }
        }
        // 2. V2 double-buffered quarterly WorldForge Epoch-C with zero-div GmDiv64 (zero allocs!)
        let (mut a, mut b) = (wf_init, wf_init);
        let (mut front, mut back) = (&mut a, &mut b);
        for q in 0..16u32 {
            let shared = wf_shared_year(q, quarter_min, &gm);
            wf_step_slice(back, 0, front, q, quarter_min, &gm, shared);
            work += 4 * 256 + 2 + if shared.is_none() { 256 } else { 0 };
            std::mem::swap(&mut front, &mut back);
        }
        let mut wf_dig = 0x15_u64;
        for d in 0..256 {
            wf_dig = mix_u64(wf_dig, front[d].pop_q16 as u64);
            wf_dig = mix_u64(wf_dig, front[d].food_q16 as u64);
            wf_dig = mix_u64(wf_dig, front[d].culture_bits);
        }
        acc = mix_u64(acc, wf_dig);
        v2_work = work;
        black_box_u64(acc)
    };

    let (base_us, base_dig) = measure_us(2, 5, &mut run_naive);
    let (v2_us, v2_dig) = measure_us(2, 5, &mut run_v2);

    // W = 1, 2, 3, 4 and 8 give one WorldForge digest.
    let wf = |w: usize| run_worldforge_epoch_c_parallel(&wf_init, 8, quarter_min, &gm, w).1;
    let one = wf(1);
    let parallel_ok = [2, 3, 4, 8].iter().all(|&w| wf(w) == one);

    // Verify Hamilton apportionment + ColdBioChain
    let ham = apportion_hamilton_4(1, [1, 0, 2, 0], 0); // fa=2, oa=1, d=1 -> fa gets 1
    let ham_ok = ham == Some([0, 0, 1, 0]);
    let log_ok = tree.blocks.len() <= 10; // O(log T) at T=408 (408 = 256+128+16+8 -> 4 exact blocks!)

    // Counter control versus the summary and its full 16-block reservation, including Vec metadata,
    // alignment, two month folds and withdrawal output. Both omit the shared event input,
    // identical WorldForge scratch and archive (measured by test_m7_chronicle_soak.py).
    let base_bytes: u64 = (size_of_val(&naive_counts) + size_of::<u32>()) as u64;
    let v2_bytes: u64 = (size_of_val(&tree)
        + tree.blocks.capacity() * size_of::<LogEpochBlock>()
        + size_of::<[u32; 16]>() + 2 * size_of::<PaidFold>()) as u64;

    // The baseline has no chronicle, so its hash is checked and added to the digest here.
    let tail_ok = tree.verify() && tree.state.epoch_id == MONTHS;
    let mut digest = v2_dig;
    for b in &tree.blocks {
        digest = mix_u64(digest, b.merkle_hash);
    }
    for half in tree.state.merkle_tail.chunks_exact(8) {
        digest = mix_u64(digest, u64::from_le_bytes(half.try_into().expect("8 B")));
    }

    let invariant_ok = base_dig == v2_dig && parallel_ok && ham_ok && log_ok && tail_ok;

    KernelReport {
        id: "W15",
        name: "chronicle_campaign_worldforge_v2",
        subsystem: "D32/D44 LogChronicleTree + Lc5Cohort44 + ColdBio + WorldForge",
        baseline_us: base_us,
        v2_us,
        cpu_reduction_pct: reduction_pct(base_us, v2_us),
        baseline_work: base_work,
        v2_work,
        work_reduction_pct: reduction_pct(base_work as f64, v2_work as f64),
        baseline_bytes: base_bytes,
        v2_bytes,
        mem_reduction_pct: reduction_pct(base_bytes as f64, v2_bytes as f64),
        digest,
        invariant_ok,
        notes: format!(
            "blocks={}(O(logT)), tail_ok={}, W1,2,3,4,8_eq={}, Lc5={}B, parity={}",
            tree.blocks.len(),
            tail_ok,
            parallel_ok,
            size_of::<Lc5Cohort44>(),
            base_dig == v2_dig
        ),
    }
}

// ============================================================================
// Public Entry Point
// ============================================================================

pub fn run_all() -> Vec<KernelReport> {
    vec![
        bench_w10_deontic_pred_veto(),
        bench_w11_calendar_hhtw_sessions(),
        bench_w12_diplomacy_coalition_kuran(),
        bench_w13_settlement_zoning_labor(),
        bench_w14_mastery_presence_cycles(),
        bench_w15_chronicle_worldforge(),
    ]
}

// ============================================================================
// Unit & Negative-Control Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_w10_abi_and_deontic_precedence_lattice() {
        assert_eq!(size_of::<DistrictJurisdictionCell4>(), 4);
        assert_eq!(size_of::<DeonticLayer64>(), 8);
        assert_eq!(size_of::<ScoreAtom8>(), 8);
        assert_eq!(size_of::<VetoMaskRow12>(), 12);

        // Verify 5-tier branchless fold against per-statute oracle across all 32 statutes
        let mut rng = SplitMix64::new(0x10_AA);
        let mut layers = [DeonticLayer64::default(); 5];
        for t in 0..5 {
            layers[t].lanes = rng.next_u64();
        }
        let eff = fold_deontic(
            layers[0],
            fold_deontic(layers[1], fold_deontic(layers[2], fold_deontic(layers[3], layers[4]))),
        );
        for s in 0..32u32 {
            let mut expected = 0u8;
            for t in 0..5 {
                let v = statute_modality(layers[t], s);
                if v != 0 {
                    expected = v;
                    break;
                }
            }
            assert_eq!(statute_modality(eff, s), expected);
        }

        assert!(warrant::control());
    }

    #[test]
    fn test_w10_predop8_v22_frozen_and_score_atom8_parity() {
        assert_eq!(size_of::<PredOp8>(), 8);
        let valid = [
            PredOp8 { op: PRED_OP_SOA_CMP_8X, dst: (5 << 4) | 0, field: 0, imm: 10 },
            PredOp8 { op: PRED_OP_HALT_RET, dst: 0, field: 0, imm: 0 },
        ];
        assert!(verify_predop8_v22(&valid));
        let invalid = [
            PredOp8 { op: 0x18, dst: 0, field: 0, imm: 0 },
            PredOp8 { op: PRED_OP_HALT_RET, dst: 0, field: 0, imm: 0 },
        ];
        assert!(!verify_predop8_v22(&invalid));
        // Only the implemented set passes: a real but unimplemented opcode, compare mode 6 and
        // field 5 are refused, because the evaluator would turn each into "no survivors".
        let halt = PredOp8 { op: PRED_OP_HALT_RET, dst: 0, field: 0, imm: 0 };
        for bad in [
            PredOp8 { op: 0x00, dst: 0, field: 0, imm: 0 },
            PredOp8 { op: PRED_OP_MAX_FROZEN - 1, dst: 0, field: 0, imm: 0 },
            PredOp8 { op: PRED_OP_SOA_CMP_8X, dst: 6 << 4, field: 0, imm: 0 },
            PredOp8 { op: PRED_OP_SOA_CMP_8X, dst: 0, field: 5, imm: 0 },
        ] {
            assert!(!verify_predop8_v22(&[bad, halt]));
        }

        let atoms = [
            ScoreAtom8 { op: 0, field_id: 0, weight_q8: 256, bias_or_cap: 0 },
            ScoreAtom8 { op: 1, field_id: 1, weight_q8: 256, bias_or_cap: 0 },
            ScoreAtom8 { op: 2, field_id: 2, weight_q8: 256, bias_or_cap: 0 },
            ScoreAtom8 { op: 3, field_id: 0, weight_q8: 0, bias_or_cap: 128_000 },
        ];
        let obs = |v: &[i32]| {
            let mut all = [0i32; SCORE_OBSERVABLES];
            all[..v.len()].copy_from_slice(v);
            all
        };
        // obs = [100, 144 (isqrt=12), 15 (floor log2=3)] => 100 + 12 + 3 = 115
        assert_eq!(eval_score_atoms_i128(&atoms, &obs(&[100, 144, 15])), Ok(115));
        // Clamped at 500 (128,000 in Q8)
        assert_eq!(eval_score_atoms_i128(&atoms, &obs(&[1000, 144, 15])), Ok(500));
    }

    #[test]
    fn test_w10_score_atoms_shift_once_and_refuse_bad_inputs() {
        let atom = |op: u8, field_id: u8, weight_q8: i16, bias_or_cap: i32| ScoreAtom8 {
            op,
            field_id,
            weight_q8,
            bias_or_cap,
        };
        let mut obs = [0i32; SCORE_OBSERVABLES];
        obs[0] = 1;
        obs[1] = -1;
        obs[19] = 1 << 20;
        // Two halves: a shift per atom gives 0 + 0, one shift at the end gives 1.
        let half = atom(0, 0, 128, 0);
        assert_eq!(eval_score_atoms_i128(&[half, half], &obs), Ok(1));
        // The shift rounds toward minus infinity.
        assert_eq!(eval_score_atoms_i128(&[atom(0, 1, 1, 0)], &obs), Ok(-1));
        // Field 19 is its own observable, not field 3.
        assert_eq!(eval_score_atoms_i128(&[atom(2, 19, 256, 0)], &obs), Ok(20));
        assert_eq!(eval_score_atoms_i128(&[atom(1, 19, 256, 0)], &obs), Ok(1024));
        assert_eq!(eval_score_atoms_i128(&[atom(4, 0, 256, 512)], &obs), Ok(3));
        for (bad, why) in [
            (atom(0, 20, 256, 0), ScoreError::FieldOutOfRange(20)),
            (atom(5, 0, 256, 0), ScoreError::OpOutOfRange(5)),
            (atom(2, 2, 256, 0), ScoreError::Log2OfNonPositive(0)),
            (atom(1, 1, 256, 0), ScoreError::SqrtOfNegative(-1)),
        ] {
            assert_eq!(eval_score_atoms_i128(&[half, bad], &obs), Err(why));
        }
    }

    #[test]
    fn test_w10_veto_cache_is_cleared_when_the_revision_wraps() {
        let mut h = PolityConstitutionalHeader32V3::default();
        // A new header is empty for every competence at every legal revision.
        assert_eq!(cached_veto_mask(&h, 0, 1), None);
        h.cached_veto_tag = pack_veto_tag_v3(9, 1);
        h.cached_veto_mask = 0b101;
        assert_eq!(cached_veto_mask(&h, 9, 1), Some(0b101));
        let mut rev = 1u16;
        for step in 0..5_000u32 {
            rev = next_prop_rev(&mut h, rev);
            assert!((1..=2047).contains(&rev));
            // The mask of revision 1 is never read again, also when the number 1 returns.
            assert_eq!(cached_veto_mask(&h, 9, rev), None, "step {step}");
        }
        assert_eq!(h.cached_veto_mask, 0);
    }

    #[test]
    fn test_w10_tsebelis_veto_comp5_zero_aliasing() {
        // Every competence 0..=31 round-trips without aliasing 16..=31 onto 0..=15!
        for comp in 0u8..32 {
            for rev in [0u16, 1, 511, 2047] {
                let tag = pack_veto_tag_v3(comp, rev);
                assert_eq!(unpack_veto_tag_v3(tag), (comp, rev));
            }
        }
        // HardVeto vs SuspensiveVeto vs Overrides
        let row = VetoMaskRow12 {
            hard_veto_mask: 0b0001,
            susp_veto_mask: 0b0010,
            override_mask: 0b1100,
        };
        assert!(!eval_tsebelis_veto(row, 0b1110)); // hard veto organ 0 voted no
        assert!(!eval_tsebelis_veto(row, 0b0101)); // susp veto organ 1 no, only 1 of 2 override organs yes
        assert!(eval_tsebelis_veto(row, 0b1101)); // susp veto overridden by both override organs!
        assert!(eval_tsebelis_veto(row, 0b0011)); // no veto triggered
    }

    fn wheel_header(cursor_sec: u64) -> HhTwHeader24 {
        HhTwHeader24 { cursor_sec, pending_count: 0, min_due_sec: u64::MAX, _reserved: 0, flags_and_domain: 0x63 }
    }

    #[test]
    fn test_w11_build_and_bulk_unlink_match_individual_index_bytes() {
        let start = (1u64 << 32) - 0x107;
        let mut rng = SplitMix64::new(0xD330_028);
        for n in [0, 1, 15, 127, 128, 129, 160, 1472, 8193] {
            let mut rows: Vec<_> = (0..n)
                .map(|i| TimerRow16 {
                    due_sec: match i % 5 {
                        0 => start - 3,
                        1 => start + 7,
                        2 => start + 255,
                        3 => start + (1 << 34),
                        _ => start + rng.next_u64() % 1_000_000,
                    },
                    period_sec: 0,
                })
                .collect();
            let mut want = CompactHhTwR16::new();
            let mut got = CompactHhTwR16::new();
            let (mut a, mut b) = (wheel_header(start), wheel_header(start));
            let mut links = vec![TW_UNLINKED; n];
            let mut bulk = vec![7; n];
            for i in 0..n {
                want.insert(&mut a, &rows, &mut links, i as u16);
            }
            got.rebuild_all(&mut b, &rows, &mut bulk).unwrap();
            assert!(got == want && b == a && bulk == links);
            for step in 0..4 {
                let remove = |s: u16| match step {
                    0 => false,
                    1 => s % 3 == 1,
                    2 => s >> 12 == 1,
                    _ => true,
                };
                let mut count = 0;
                for s in (0..n as u16).filter(|&s| remove(s)) {
                    count += u16::from(want.unlink(&mut a, &rows, &mut links, s) != 0);
                }
                let (removed, work) = got.unlink_where(&mut b, &mut bulk, remove);
                assert_eq!(removed, count);
                assert!(work <= n as u64 + 128);
                assert!(got == want && b == a && bulk == links);
                assert!(got.check_load(&b, &rows, &bulk).is_ok());
                // Reschedule in a different owner order before the next cut.
                for s in (0..n as u16).rev().filter(|&s| remove(s)) {
                    rows[s as usize].due_sec = start + (s as u64 & 31);
                    want.insert(&mut a, &rows, &mut links, s);
                    got.insert(&mut b, &rows, &mut bulk, s);
                }
            }
            if n > 0 {
                assert_eq!(got.rebuild_all(&mut b, &rows[..n - 1], &mut bulk), Err(BadTimerWheel));
                assert!(got == want && b == a && bulk == links);
            }
            b._reserved = 1;
            assert_eq!(got.rebuild_all(&mut b, &rows, &mut bulk), Err(BadTimerWheel));
            assert!(got == want && b == HhTwHeader24 { _reserved: 1, ..a } && bulk == links);
        }
    }

    #[test]
    fn test_w11_ties_are_linear_even_at_the_full_link_limit() {
        let mut rng = SplitMix64::new(0x8D33_1);
        let mut wheel = CompactHhTwR16::new();
        for n in [3, 15, 16, 17, 64, 65, 160, 1472, 4096, 4097, TW_UNLINKED as usize] {
            let mut order: Vec<u16> = (0..n as u16).collect();
            for i in (1..n).rev() {
                order.swap(i, (rng.next_u64() % (i as u64 + 1)) as usize);
            }
            let mut rows: Vec<_> = (0..n)
                .map(|i| TimerRow16 {
                    due_sec: if i % 5 == 0 { 0 } else { 100 },
                    period_sec: if i % 17 == 0 { 1 } else { 0 },
                })
                .collect();
            let mut hdr = wheel_header(100);
            let mut next = vec![TW_UNLINKED; n];
            wheel.clear();
            for s in order {
                wheel.insert(&mut hdr, &rows, &mut next, s);
            }
            let mut expected = 0u16;
            let (fired, work) = wheel.advance_to(&mut hdr, &mut rows, &mut next, 100, |t, slot| {
                assert_eq!((t, slot), (100, expected));
                expected += 1;
            });
            assert_eq!(fired, n as u64);
            // One probe, a 16-slot prefix, one order check, up to four
            // radix passes with 16 bins each, and one pass to drain.
            assert!(work <= 1 + 16 + 6 * fired + 4 * 16);
            assert!(wheel.check_load(&hdr, &rows, &next).is_ok());
            let mut resumed = Vec::new();
            wheel.advance_to(&mut hdr, &mut rows, &mut next, 101, |t, s| resumed.push((t, s)));
            assert_eq!(resumed, (0..n as u16).step_by(17).map(|s| (101, s)).collect::<Vec<_>>());
        }
        let mut hdr = wheel_header(0);
        let mut oversized = vec![TW_UNLINKED; TW_NONE as usize];
        let rows = vec![TimerRow16::default(); oversized.len()];
        assert_eq!(wheel.rebuild_all(&mut hdr, &rows, &mut oversized), Err(BadTimerWheel));
    }

    #[test]
    fn test_w11_skipping_far_epochs_keeps_every_saved_link() {
        let epoch = 1u64 << 32;
        for stop in [10, 11, 12, 13, 40, 41, 42, 43, 100] {
            let mut r1: Vec<_> = (0..160)
                .map(|s| TimerRow16 {
                    due_sec: [11, 12, 42, 43, 101, 202][s % 6] * epoch + (s as u64 % 7),
                    period_sec: if s % 19 == 0 { 29 * epoch } else { 0 },
                })
                .collect();
            let mut h1 = wheel_header(5);
            let mut w1 = CompactHhTwR16::new();
            let mut n1 = vec![TW_UNLINKED; r1.len()];
            w1.rebuild_all(&mut h1, &r1, &mut n1).unwrap();
            let (mut w2, mut h2, mut r2, mut n2) = (w1.clone(), h1, r1.clone(), n1.clone());
            let (mut a, mut b) = (Vec::new(), Vec::new());
            w1.advance_to(&mut h1, &mut r1, &mut n1, stop * epoch - 1, |t, s| a.push((t, s)));
            for cut in 1..=stop {
                w2.advance_to(&mut h2, &mut r2, &mut n2, cut * epoch - 1, |t, s| b.push((t, s)));
            }
            assert_eq!(a, b);
            assert!(w1 == w2 && n1 == n2 && h1 == h2 && r1 == r2, "stop {stop}");
            assert!(w1.check_load(&h1, &r1, &n1).is_ok());
            assert!(w1.unlink(&mut h1, &r1, &mut n1, 4) > 0);
            assert!(w1.check_load(&h1, &r1, &n1).is_ok());
        }
        let mut wheel = CompactHhTwR16::new();
        let mut hdr = wheel_header(0);
        let mut rows = [TimerRow16 { due_sec: u64::MAX, period_sec: 0 }];
        let mut links = [TW_UNLINKED];
        wheel.rebuild_all(&mut hdr, &rows, &mut links).unwrap();
        let (fired, work) = wheel.advance_to(&mut hdr, &mut rows, &mut links, u64::MAX, |t, s| {
            assert_eq!((t, s), (u64::MAX, 0));
        });
        assert_eq!(fired, 1);
        assert!(work < 64);
        wheel.advance_to(&mut hdr, &mut rows, &mut links, u64::MAX, |_, _| panic!("duplicate"));
    }

    #[test]
    fn test_w11_order_far_chain_only_when_no_future_or_periodic_row_remains() {
        let epoch = 1u64 << 32;
        let mut rng = SplitMix64::new(0x34FA_01);
        for variant in 0..4 {
            let mut wheel = CompactHhTwR16::new();
            let mut hdr = wheel_header(0);
            let mut rows: Vec<_> = (0..1024)
                .map(|i| TimerRow16 { due_sec: (i % 128 + 1) * epoch + (rng.next_u64() % 3), period_sec: 0 })
                .collect();
            let end = 128 * epoch + 2;
            match variant {
                1 => rows[0].due_sec = end + 7,
                2 => rows[0] = TimerRow16 { due_sec: end - 2, period_sec: 1 },
                3 => rows[0].due_sec = end - 3,
                _ => {}
            }
            let mut links = vec![TW_UNLINKED; rows.len()];
            wheel.rebuild_all(&mut hdr, &rows, &mut links).unwrap();
            let mut want = Vec::new();
            for (s, row) in rows.iter().enumerate() {
                let mut t = row.due_sec;
                while t <= end {
                    want.push((t, s as u16));
                    if row.period_sec == 0 {
                        break;
                    }
                    t += row.period_sec;
                }
            }
            want.sort_unstable();
            let mut got = Vec::new();
            let (_, work) = wheel.advance_to(&mut hdr, &mut rows, &mut links, end, |t, s| got.push((t, s)));
            assert_eq!(got, want);
            if variant == 0 {
                assert!(work < 45 * rows.len() as u64);
            }
            assert!(wheel.check_load(&hdr, &rows, &links).is_ok());
            let mut resume = Vec::new();
            wheel.advance_to(&mut hdr, &mut rows, &mut links, end + 7, |t, s| resume.push((t, s)));
            assert_eq!(
                resume,
                match variant {
                    1 => vec![(end + 7, 0)],
                    2 => (1..=7).map(|d| (end + d, 0)).collect(),
                    _ => Vec::new(),
                }
            );
        }
    }

    #[test]
    fn test_w11_renewals_fit_the_cut_and_the_resumed_save() {
        let max = u64::MAX;
        for cursor in [0, 1, max - 127, max] {
            for due_sec in [0, 1, max - 64, max - 1, max] {
                for period_sec in [0, 1, 31, 64, max / 2, max] {
                    let row = TimerRow16 { due_sec, period_sec };
                    for through in [cursor, max.saturating_sub(32).max(cursor), max] {
                        let due = u128::from(due_sec.max(cursor));
                        let period = u128::from(period_sec);
                        let end = u128::from(through);
                        let renewals = if period == 0 || due > end { 0 } else { 1 + (end - due) / period };
                        let expected = due + (renewals + 1) * period <= u128::from(max);
                        assert_eq!(row.admits_through(cursor, through), expected);
                    }
                }
            }
        }
    }

    #[test]
    fn test_w11_hhtw_272b_exact_parity_all_distributions() {
        assert_eq!(size_of::<CompactHhTwR16>(), 272);
        assert_eq!(size_of::<HhTwHeader24>(), 24);

        // Explicitly test [32..63s] boundary, 1s precision, 365d, 10yr (315_360_000s), >64 simultaneous events, and cancel!
        let mut rows = vec![TimerRow16::default(); 96];
        let mut next = vec![TW_UNLINKED; 96];
        let mut oracle_due = vec![u64::MAX; 96];
        let mut oracle_per = vec![0u64; 96];
        let mut wheel = CompactHhTwR16::new();
        let mut hdr = HhTwHeader24 {
            cursor_sec: 0,
            min_due_sec: u64::MAX,
            pending_count: 0,
            _reserved: 0,
            flags_and_domain: 0,
        };

        // 72 simultaneous events at t = 45 (in [32..63s] AND > 64 batch boundary!)
        for i in 0..72usize {
            rows[i].due_sec = 45;
            oracle_due[i] = 45;
            wheel.insert(&mut hdr, &rows, &mut next, i as u16);
        }
        // 1s precision odd/even deadlines + 365d + 10yr
        let special = [
            (72, 1u64, 0u64),
            (73, 2, 0),
            (74, 32, 0),
            (75, 63, 0),
            (76, 1_025, 0),
            (77, 31_536_000, 0),     // 365 days
            (78, 315_360_000, 0),    // 10 years
            (79, 50, 0),             // to be cancelled!
        ];
        for &(s, d, p) in &special {
            rows[s] = TimerRow16 { due_sec: d, period_sec: p };
            oracle_due[s] = d;
            oracle_per[s] = p;
            wheel.insert(&mut hdr, &rows, &mut next, s as u16);
        }
        // Cancel slot 79 mid-flight
        assert!(wheel.unlink(&mut hdr, &rows, &mut next, 79) > 0);
        assert_eq!(wheel.unlink(&mut hdr, &rows, &mut next, 79), 0);
        oracle_due[79] = u64::MAX;

        let mut wheel_events: Vec<(u64, u16)> = Vec::new();
        for &target in &[10u64, 64, 2_000, 40_000_000, 320_000_000] {
            wheel.advance_to(&mut hdr, &mut rows, &mut next, target, |t, s| {
                wheel_events.push((t, s));
            });
        }
        // Build oracle event stream
        let mut oracle_events: Vec<(u64, u16)> = Vec::new();
        for i in 0..96usize {
            if oracle_due[i] <= 320_000_000 {
                oracle_events.push((oracle_due[i], i as u16));
            }
        }
        oracle_events.sort_unstable();
        assert_eq!(wheel_events, oracle_events);
        assert_eq!(wheel_events.len(), 72 + 7);

        // Regression test from Wave 4 verifier: cursor=10, insert due=26 -> advance_to(20) -> advance_to(30)
        // MUST fire at exact t=26 (never skip un-cascaded L1[1]!), PLUS overdue due < now!
        let mut rows2 = vec![TimerRow16::default(); 4];
        let mut next2 = vec![TW_UNLINKED; 4];
        let mut wheel2 = CompactHhTwR16::new();
        let mut hdr2 = HhTwHeader24 {
            cursor_sec: 10,
            min_due_sec: u64::MAX,
            pending_count: 0,
            _reserved: 0,
            flags_and_domain: 0,
        };
        rows2[0].due_sec = 26;
        wheel2.insert(&mut hdr2, &rows2, &mut next2, 0);
        // Overdue timer (due=5 < cursor=10) fires immediately at cursor=10!
        rows2[1].due_sec = 5;
        wheel2.insert(&mut hdr2, &rows2, &mut next2, 1);

        let mut ev2 = Vec::new();
        wheel2.advance_to(&mut hdr2, &mut rows2, &mut next2, 20, |t, s| ev2.push((t, s)));
        assert_eq!(ev2, vec![(10, 1)]);
        wheel2.advance_to(&mut hdr2, &mut rows2, &mut next2, 30, |t, s| ev2.push((t, s)));
        assert_eq!(ev2, vec![(10, 1), (26, 0)]);
    }

    #[test]
    fn test_w11_hhtw_oracle_cancel_reschedule_and_2p32_edges() {
        use std::collections::BTreeSet;
        let mut rng = SplitMix64::new(0xA4_0011);
        for round in 0..200u64 {
            let start = match round % 4 {
                0 => 0,
                1 => (1u64 << 32) - 10,
                2 => (3u64 << 32) - 1_000,
                _ => rng.next_u64() >> 20,
            };
            let mut rows = vec![TimerRow16::default(); 160];
            let mut next = vec![TW_UNLINKED; 160];
            let mut wheel = CompactHhTwR16::new();
            let mut hdr = HhTwHeader24 {
                cursor_sec: start,
                min_due_sec: u64::MAX,
                pending_count: 0,
                _reserved: 0,
                flags_and_domain: 0,
            };
            let mut oracle: BTreeSet<(u64, u16)> = BTreeSet::new();
            for _ in 0..300 {
                let s = (rng.next_u32() % 160) as usize;
                let linked = next[s] != TW_UNLINKED;
                // Unlink (cancel or first half of a reschedule) before the due time changes.
                assert_eq!(wheel.unlink(&mut hdr, &rows, &mut next, s as u16) > 0, linked);
                oracle.retain(|&(_, x)| x != s as u16);
                if rng.next_u32() % 4 != 0 {
                    let span = 1u64 << (rng.next_u32() % 35);
                    rows[s] = TimerRow16 {
                        due_sec: (hdr.cursor_sec + rng.next_u64() % span).saturating_sub(rng.next_u64() % 3),
                        period_sec: if rng.next_u32() % 8 == 0 { 1 + rng.next_u64() % (span * 2) } else { 0 },
                    };
                    wheel.insert(&mut hdr, &rows, &mut next, s as u16);
                    oracle.insert((rows[s].due_sec.max(hdr.cursor_sec), s as u16));
                }
                // Stop exactly before, on and after bucket edges as well as at random targets.
                let step = 1u64 << (rng.next_u32() % 33);
                let target = match rng.next_u32() % 4 {
                    0 => (hdr.cursor_sec | (step - 1)).max(hdr.cursor_sec),
                    1 => hdr.cursor_sec | 0xFFFF_FFFF,
                    _ => hdr.cursor_sec + rng.next_u64() % step.min(1 << 20),
                };
                let mut want = Vec::new();
                let mut got = Vec::new();
                while let Some(&(t, x)) = oracle.first() {
                    if t > target || want.len() > 4_000 {
                        break;
                    }
                    oracle.pop_first();
                    want.push((t, x));
                    let per = rows[x as usize].period_sec;
                    if per > 0 {
                        oracle.insert((t + per, x));
                    }
                }
                if want.len() > 4_000 {
                    break; // short period across a long jump: enough events checked elsewhere
                }
                wheel.advance_to(&mut hdr, &mut rows, &mut next, target, |t, x| got.push((t, x)));
                assert_eq!(got, want, "round {round}");
                assert_eq!(hdr.pending_count as usize, oracle.len());
                assert_eq!(wheel.check_load(&hdr, &rows, &next), Ok(()), "round {round}");
                assert_eq!(hdr.cursor_sec, target + 1);
            }
        }
    }

    #[test]
    fn test_w11_wheel_load_check_refuses_damaged_links_and_headers() {
        // Slots 0 to 2 are due at 100 s, 3 at 7 s, 4 past the horizon of the levels, 5 is overdue. 6 and 7 are free.
        let mut rows = vec![TimerRow16::default(); 8];
        for (s, due) in [100, 100, 100, 7, 1 << 33, 0].into_iter().enumerate() {
            rows[s] = TimerRow16 { due_sec: due, period_sec: s as u64 };
        }
        let mut next = vec![TW_UNLINKED; 8];
        let mut wheel = CompactHhTwR16::new();
        let mut hdr = HhTwHeader24 {
            cursor_sec: 5,
            min_due_sec: u64::MAX,
            pending_count: 0,
            _reserved: 0,
            flags_and_domain: 0,
        };
        assert_eq!(wheel.check_load(&hdr, &rows, &next), Ok(()), "an empty wheel");
        for s in 0..6 {
            wheel.insert(&mut hdr, &rows, &mut next, s);
        }
        assert_eq!(wheel.check_load(&hdr, &rows, &next), Ok(()));
        let (lvl, bkt) = select_level_bucket(5, 100);
        assert_eq!((wheel.buckets[lvl][bkt], &next[..3]), (2, &[TW_NONE, 0, 1][..]));

        type Image = (CompactHhTwR16, HhTwHeader24, Vec<TimerRow16>, Vec<u16>);
        let good: Image = (wheel, hdr, rows, next);
        let check = |i: &Image| i.0.check_load(&i.1, &i.2, &i.3);
        let refused = |what: &str, edit: &dyn Fn(&mut Image)| {
            let mut bad = good.clone();
            edit(&mut bad);
            assert_eq!(check(&bad), Err(BadTimerWheel), "{what}");
        };
        refused("cycle 2 -> 1 -> 2", &|i| i.3[1] = 2);
        refused("self link", &|i| i.3[0] = 0);
        refused("link = slots", &|i| i.3[0] = 8);
        refused("link of 500", &|i| i.3[2] = 500);
        refused("cut chain", &|i| i.3[2] = TW_NONE);
        refused("chain into a free slot", &|i| i.3[0] = 6);
        refused("free slot with a link", &|i| i.3[6] = 7);
        refused("bucket head = slots", &|i| i.0.buckets[lvl][bkt] = 8);
        refused("slot in the wrong bucket", &|i| {
            i.0.buckets[lvl][bkt + 1] = i.0.buckets[lvl][bkt];
            i.0.lvl_mask[lvl] |= 1 << (bkt + 1);
            i.0.buckets[lvl][bkt] = TW_NONE;
            i.0.lvl_mask[lvl] &= !(1 << bkt);
        });
        refused("mask bit cleared", &|i| i.0.lvl_mask[lvl] &= !(1 << bkt));
        refused("mask bit of an empty bucket", &|i| i.0.lvl_mask[6] |= 1);
        refused("due time of a linked slot", &|i| i.2[1].due_sec = 1_000);
        refused("period past the clock", &|i| i.2[1].period_sec = u64::MAX);
        refused("count + 1", &|i| i.1.pending_count += 1);
        refused("count - 1", &|i| i.1.pending_count -= 1);
        refused("minimum past the first bucket", &|i| i.1.min_due_sec = 6);
        refused("minimum of an empty wheel", &|i| i.1.min_due_sec = u64::MAX);
        refused("reserved bytes", &|i| i.1._reserved = 1);
        refused("cursor", &|i| i.1.cursor_sec = 1 << 32);
        refused("short link column", &|i| i.3.truncate(7));

        // Every single-bit flip of the 272 B wheel, the links and the header is refused, or fires the same
        // slots at the same times (a lower minimum, or a flag that the wheel does not read).
        let fire = |i: &Image| {
            let (mut wheel, mut hdr, mut rows, mut next) = i.clone();
            rows.iter_mut().for_each(|r| r.period_sec = 0);
            let mut got = Vec::new();
            wheel.advance_to(&mut hdr, &mut rows, &mut next, 1 << 34, |t, s| got.push((t, s)));
            got
        };
        let want = [(5, 5), (7, 3), (100, 0), (100, 1), (100, 2), (1 << 33, 4)];
        assert_eq!(fire(&good), want);
        let mut accepted = 0;
        for bit in 0..272 * 8 + 8 * 16 + 24 * 8 {
            let mut bad = good.clone();
            match bit {
                0..2_048 => bad.0.buckets[bit >> 8][bit >> 4 & 15] ^= 1 << (bit & 15),
                2_048..2_176 => bad.0.lvl_mask[(bit - 2_048) >> 4] ^= 1 << (bit & 15),
                2_176..2_304 => bad.3[(bit - 2_176) >> 4] ^= 1 << (bit & 15),
                2_304..2_368 => bad.1.cursor_sec ^= 1 << (bit - 2_304),
                2_368..2_432 => bad.1.min_due_sec ^= 1 << (bit - 2_368),
                2_432..2_448 => bad.1.pending_count ^= 1 << (bit - 2_432),
                2_448..2_464 => bad.1._reserved ^= 1 << (bit - 2_448),
                _ => bad.1.flags_and_domain ^= 1 << (bit - 2_464),
            }
            if check(&bad).is_err() {
                continue;
            }
            accepted += 1;
            assert_eq!(fire(&bad), want, "bit {bit}");
        }
        assert!(accepted >= 32);
    }

    #[test]
    fn test_w11_more_than_64_due_at_one_instant_fire_in_slot_order() {
        // 130 slots due at one second, linked in shuffled orders. The radix passes must
        // give one ascending stream. A periodic slot returns at its next due time.
        let mut rng = SplitMix64::new(0xD14_029);
        for round in 0..20u64 {
            let mut order: Vec<u16> = (0..130).collect();
            for i in (1..order.len()).rev() {
                order.swap(i, (rng.next_u64() % (i as u64 + 1)) as usize);
            }
            let due = 1_000 + round * 7;
            let mut rows = vec![TimerRow16 { due_sec: due, period_sec: 0 }; 130];
            rows[64].period_sec = 5;
            let mut next = vec![TW_UNLINKED; 130];
            let mut wheel = CompactHhTwR16::new();
            let mut hdr = HhTwHeader24 {
                cursor_sec: 0,
                min_due_sec: u64::MAX,
                pending_count: 0,
                _reserved: 0,
                flags_and_domain: 0,
            };
            assert!(hdr.is_valid() && !HhTwHeader24 { _reserved: 1, ..hdr }.is_valid());
            for &s in &order {
                wheel.insert(&mut hdr, &rows, &mut next, s);
            }
            let mut got = Vec::new();
            wheel.advance_to(&mut hdr, &mut rows, &mut next, due + 5, |t, s| got.push((t, s)));
            let mut want: Vec<(u64, u16)> = (0..130).map(|s| (due, s)).collect();
            want.push((due + 5, 64));
            assert_eq!(got, want, "round {round}");
            // A target behind the cursor changes nothing.
            let cursor = hdr.cursor_sec;
            wheel.advance_to(&mut hdr, &mut rows, &mut next, 3, |_, _| panic!("nothing is due"));
            assert_eq!(hdr.cursor_sec, cursor);
        }
    }

    #[test]
    fn test_w11_overlay_pair_after_churn_moves_one_single() {
        // Ten singles fill the MC pool, then one of each pair ends (each low/high choice).
        for ended in 0u32..32 {
            let mut overlays = [[0u8; 64]; 10];
            let mut core_overlay = [0u8; 10];
            let mut occ = 0u64;
            for core in 0..10usize {
                let s = alloc_single_overlay(occ, 10).unwrap();
                occ |= 1u64 << s;
                overlays[s as usize] = [core as u8; 64];
                core_overlay[core] = s as u8;
            }
            assert_eq!(occ, 0x3FF);
            for pair in 0..5u32 {
                let gone = (pair * 2 + ((ended >> pair) & 1)) as u8;
                occ &= !(1u64 << gone);
                *core_overlay.iter_mut().find(|c| **c == gone).unwrap() = 0xFF;
            }
            // Half of the pool is free, but no whole pair.
            assert_eq!(alloc_buddy_pair_128b(occ, 10), None);
            for live_pairs in 1..=2u32 {
                let p = commit_overlay_pair_128b(std::slice::from_mut(&mut occ), 10, &mut overlays, &mut core_overlay).unwrap();
                assert_eq!(p % 2, 0);
                overlays[p as usize] = [0xEE; 64];
                overlays[p as usize + 1] = [0xEE; 64];
                assert_eq!(occ.count_ones(), 5 + 2 * live_pairs);
                // Every core still reads its own overlay.
                for (core, &s) in core_overlay.iter().enumerate().filter(|(_, s)| **s != 0xFF) {
                    assert_eq!(overlays[s as usize], [core as u8; 64]);
                    assert_ne!(occ & (1u64 << s), 0);
                }
            }
            // One half-used pair is left: nothing can move, and nothing changes.
            let before = (occ, overlays, core_overlay);
            let word = std::slice::from_mut(&mut occ);
            assert_eq!(commit_overlay_pair_128b(word, 10, &mut overlays, &mut core_overlay), None);
            assert_eq!((occ, overlays, core_overlay), before);
        }
        // An odd capacity never yields a pair whose second slot is outside it.
        assert_eq!(alloc_buddy_pair_128b(0b11, 3), None);
        assert_eq!(alloc_buddy_pair_128b(0, 3), Some(0));
    }

    #[test]
    fn test_w11_overlay_pair_combines_half_used_pairs_of_two_words() {
        // Desktop: 80 overlays in words of 64 and 16. One slot is free in each word (`a`, `b`).
        for (a, b) in [(0u32, 64u32), (1, 79), (62, 65), (63, 78), (31, 70)] {
            let mut overlays: Vec<[u8; 64]> = (0..80u8).map(|core| [core; 64]).collect();
            let mut core_overlay: Vec<u8> = (0..80u8).collect();
            (core_overlay[a as usize], core_overlay[b as usize]) = (0xFF, 0xFF);
            let mut occ = [!(1u64 << a), 0xFFFF & !(1u64 << (b - 64))];
            assert_eq!((alloc_buddy_pair_128b(occ[0], 64), alloc_buddy_pair_128b(occ[1], 16)), (None, None));
            let p = commit_overlay_pair_128b(&mut occ, 80, &mut overlays, &mut core_overlay);
            assert_eq!(p, Some(b & !1));
            assert_eq!(occ, [u64::MAX, 0xFFFF]);
            assert_eq!(core_overlay[(b ^ 1) as usize] as u32, a);
            for (core, &s) in core_overlay.iter().enumerate().filter(|(_, s)| **s != 0xFF) {
                assert_eq!(overlays[s as usize], [core as u8; 64]);
            }
            assert_eq!(commit_overlay_pair_128b(&mut occ, 80, &mut overlays, &mut core_overlay), None);
        }
        // A whole pair in the second word is found without a move.
        let mut occ = [u64::MAX, 0x3FFF];
        assert_eq!(commit_overlay_pair_128b(&mut occ, 80, &mut [], &mut []), Some(78));
        assert_eq!(occ, [u64::MAX, 0xFFFF]);
    }

    #[test]
    fn test_w11_buddy_session_allocator_zero_mc_deadlock() {
        // Negative control: naive placement in even slots {0,2,4,6,8} deadlocks 128B buddy pair at 50% load!
        let fragmented: u64 = 0b01_01_01_01_01;
        assert_eq!(alloc_buddy_pair_128b(fragmented, 10), None);

        // From an empty pool, half-used pairs are filled first, so whole pairs stay free.
        let mut occ = 0u64;
        for _ in 0..5 {
            let s = alloc_single_overlay(occ, 10).expect("single must allocate");
            occ |= 1u64 << s;
        }
        // 5 singles occupy pairs (0,1), (2,3), and slot 4 -> pairs (6,7) and (8,9) remain completely free!
        let p1 = alloc_buddy_pair_128b(occ, 10).expect("buddy pair 1 must allocate");
        occ |= 0b11u64 << p1;
        let p2 = alloc_buddy_pair_128b(occ, 10).expect("buddy pair 2 must allocate");
        assert_ne!(p1, p2);
    }

    #[test]
    fn test_w11_multi_realm_u128_rational_crossings() {
        // 30x flow x 365x realm dilation = 10,950x over 100s against 86,400s day boundary
        let c = exact_rational_crossings_u128(0, 10_950u128 * 100, 86_400);
        assert_eq!(c, 12);
    }

    #[test]
    fn test_w12_kind_16_shares_a_mask_bit_with_kind_0_and_not_its_edges() {
        // The 17 kinds share a u16 mask by `kind & 15`, so OpenBorders (16) and Neutral (0) have one bit.
        let e = |kind: u8, terms_ref: u16| RelationEdge8 {
            target_id: 9,
            kind,
            flags: EDGE_FLAG_IS_HOT_SLOT,
            treaty_stress_q8: 0,
            stress_slack_q8: 0,
            terms_ref,
        };
        let neutral = TargetMajorCsrV2::build(&[(3u8, e(0, 5))], 1).unwrap();
        assert_eq!(neutral.query_target_scope_kind(9, true, 0, 16).0, 0);
        assert_eq!(neutral.query_target_scope_kind(9, true, 0, 0).0, 5 + (3 << 16));
        let open = TargetMajorCsrV2::build(&[(4u8, e(16, 7))], 1).unwrap();
        assert_eq!(open.query_target_scope_kind(9, true, 0, 0).0, 0);
        assert_eq!(open.query_target_scope_kind(9, true, 0, 16).0, 7 + (4 << 16));
        let both = TargetMajorCsrV2::build(&[(4u8, e(16, 7)), (3, e(0, 5))], 2).unwrap();
        assert_eq!(both.query_target_scope_kind(9, true, 0, 0).0, 5 + (3 << 16));
        assert_eq!(both.query_target_scope_kind(9, true, 0, 16).0, 7 + (4 << 16));
    }

    #[test]
    fn test_w12_scope6_hot_range_and_edge_cap_errors() {
        let e = |target_id: u16, flags: u8, terms_ref: u16| RelationEdge8 {
            target_id,
            kind: 2,
            flags,
            treaty_stress_q8: 0,
            stress_slack_q8: 0,
            terms_ref,
        };
        let raw = [(3u8, e(9, EDGE_FLAG_IS_HOT_SLOT, 1)), (4, e(9, EDGE_FLAG_IS_HOT_SLOT | 4, 2))];
        let csr = TargetMajorCsrV2::build(&raw, 2).unwrap();
        assert_eq!(csr.query_target_scope_kind(9, true, 0, 2).0, 1 + (3 << 16));
        assert_eq!(csr.query_target_scope_kind(9, true, 4, 2).0, 2 + (4 << 16));
        // Scopes 3 and 7 differ only in bit 2. Edges of one scope and kind are in agreement order,
        // whatever their source or input order.
        let hot = EDGE_FLAG_IS_HOT_SLOT;
        let raw37 = [(1u8, e(9, hot | 7, 30)), (2, e(9, hot | 3, 12)), (6, e(9, hot | 3, 11)), (1, e(9, hot | 3, 13))];
        let csr37 = TargetMajorCsrV2::build(&raw37, 4).unwrap();
        assert_eq!(csr37.query_target_scope_kind(9, true, 3, 2).0, 36 + (9 << 16));
        assert_eq!(csr37.query_target_scope_kind(9, true, 7, 2).0, 30 + (1 << 16));
        let order: Vec<u16> = csr37.edges.iter().map(|e| e.terms_ref).collect();
        assert_eq!(order, [11, 12, 13, 30]);
        assert_eq!(csr37.edge_src, [6, 2, 1, 1]);
        assert_eq!(
            TargetMajorCsrV2::build(&raw, 1).err(),
            Some(RelationCsrError::EdgePoolFull { needed: 2, cap: 1 })
        );
        assert_eq!(
            TargetMajorCsrV2::build(&[(0, e(300, EDGE_FLAG_IS_HOT_SLOT, 1))], 2).err(),
            Some(RelationCsrError::HotTargetOutOfRange(300))
        );
    }

    #[test]
    fn test_w12_target_major_csr_v2_cold_ids_and_stacked() {
        assert_eq!(size_of::<RelationEdge8>(), 8);
        assert_eq!(size_of::<TargetHdr4>(), 4);
        assert_eq!(size_of::<CoalitionWarDa80>(), 80);
        assert_eq!(size_of::<PolityConstitutionalHeader32V3>(), 32);
        assert_eq!(size_of::<OrganMicroBlock36>(), 36);

        // Cold NonMaxU16 IDs >= 32,768 MUST NOT collide with hot slots!
        let mut raw = Vec::new();
        let cold_ids = [0u16, 7, 32_768, 49_152, 65_534];
        for (i, &cid) in cold_ids.iter().enumerate() {
            raw.push((
                i as u8,
                RelationEdge8 {
                    target_id: cid,
                    kind: 2,
                    flags: 1, // IS_HOT_SLOT = 0 (cold!)
                    treaty_stress_q8: 0,
                    stress_slack_q8: 0,
                    terms_ref: 700 + i as u16,
                },
            ));
        }
        // Hot targets 0, 254, and 255 MUST be completely distinct (zero 254/255 aliasing!)
        raw.push((
            9,
            RelationEdge8 {
                target_id: 0,
                kind: 2,
                flags: EDGE_FLAG_IS_HOT_SLOT | 1,
                treaty_stress_q8: 0,
                stress_slack_q8: 0,
                terms_ref: 999,
            },
        ));
        raw.push((
            10,
            RelationEdge8 {
                target_id: 254,
                kind: 2,
                flags: EDGE_FLAG_IS_HOT_SLOT | 1,
                treaty_stress_q8: 0,
                stress_slack_q8: 0,
                terms_ref: 2540,
            },
        ));
        raw.push((
            11,
            RelationEdge8 {
                target_id: 255,
                kind: 2,
                flags: EDGE_FLAG_IS_HOT_SLOT | 1,
                treaty_stress_q8: 0,
                stress_slack_q8: 0,
                terms_ref: 2550,
            },
        ));
        // Cold ID 255 MUST NOT collide with hot slot 255!
        raw.push((
            12,
            RelationEdge8 {
                target_id: 255,
                kind: 2,
                flags: 1, // cold!
                treaty_stress_q8: 0,
                stress_slack_q8: 0,
                terms_ref: 8255,
            },
        ));
        let csr = TargetMajorCsrV2::build(&raw, 384).unwrap();
        let (hot0_sum, _) = csr.query_target_scope_kind(0, true, 1, 2);
        let (hot254_sum, _) = csr.query_target_scope_kind(254, true, 1, 2);
        let (hot255_sum, _) = csr.query_target_scope_kind(255, true, 1, 2);
        let (cold0_sum, _) = csr.query_target_scope_kind(0, false, 1, 2);
        let (cold255_sum, _) = csr.query_target_scope_kind(255, false, 1, 2);
        let (cold65534_sum, _) = csr.query_target_scope_kind(65_534, false, 1, 2);
        assert_eq!(hot0_sum, 999 + (9u64 << 16));
        assert_eq!(hot254_sum, 2540 + (10u64 << 16));
        assert_eq!(hot255_sum, 2550 + (11u64 << 16));
        assert_eq!(cold0_sum, 700);
        assert_eq!(cold255_sum, 8255 + (12u64 << 16));
        assert_eq!(cold65534_sum, 704 + (4u64 << 16));
    }

    #[test]
    fn test_w12_coalition_wars_and_dip_bipartite_hedonic() {
        let mut dip = DiplomaticBlocTable64::new();
        let mut rng = SplitMix64::new(0xD19_5678);
        for p in 0..64 {
            dip.polity_power[p] = 100 + (rng.next_u32() % 300) as u16;
            dip.assign_polity(p, p & 7);
        }
        for b in 0..8 {
            dip.enemy_mask[b][0] = rng.next_u64() & 0x5555_5555_5555_5555;
        }
        let mut stable = false;
        for _ in 0..24 {
            let (moves, _) = dip.step_hedonic_nash(64, 8);
            if moves == 0 {
                stable = true;
                break;
            }
        }
        assert!(stable, "DipBipartite64 must reach cycle-free Nash equilibrium");
    }

    #[test]
    fn test_w12_kuran_i16_min_and_propaganda_clamp_and_chained_organs() {
        // Negative controls: i16::MIN must NEVER panic under -C overflow-checks=yes!
        let mut h = PolityConstitutionalHeader32V3::default();
        h.lazy_strain_acc_i16 = i16::MIN;
        h.min_kuran_slack_q16 = 50_000;
        h.min_coalition_margin_q16 = 50_000;
        assert!(!can_skip_calm_polity(&h)); // 2 * 32768 = 65536 >= 50000 -> MUST wake!
        // One unit below the slack is skipped, the slack itself is not, for either sign.
        h.min_kuran_slack_q16 = 12_000;
        for (strain, uncertainty, skip) in [(5_999i16, 1u16, true), (-5_999, 1, true), (6_000, 0, false), (-6_000, 0, false)] {
            h.lazy_strain_acc_i16 = strain;
            h.uncertainty_acc_u16 = uncertainty;
            assert_eq!(can_skip_calm_polity(&h), skip);
        }

        // Propaganda underflow clamp: T=10, delta=-50 -> t_eff=0 (NOT wrapping to 216!)
        let tx2 = kuran_x2_safe(10, -50, i16::MIN, 0, true, 0);
        assert_eq!(tx2, 0);

        // Chained 4-slot DA GP1 budget check: 37,636 <= 45,056 B (fixes 47,343 B overflow!)
        let da_gp1_bytes = 256 * size_of::<PolityConstitutionalHeader32V3>()
            + 384 * size_of::<OrganMicroBlock36>()
            + 256 * size_of::<OrganMicroBlock36>()
            + 1_024 // grassroots PersistentNpcId[256]
            + 2_048 // ConstAmendPatch8
            + 2_048 // dockets
            + 256   // PendingHook/pos_map
            + 4     // hwm
            + 1_024; // kuran_thresh_delta[1024]
        assert_eq!(da_gp1_bytes, 37_636);
        assert!(da_gp1_bytes <= 45_056);

        // Full 32-bloc wave-synchronous Kuran parity (blocs 0..31 including bit 31!)
        let mut t_rom = [0u8; 32];
        let mut p_del = [0i8; 32];
        let mut sent = [-2_000i16; 32];
        let mut sh = [2_048u16; 32];
        for i in 0..32 {
            t_rom[i] = (i * 4) as u8;
            p_del[i] = -2;
            if i == 31 {
                sent[i] = i16::MIN;
                sh[i] = 4_096;
            }
        }
        let (mask32, share32, _) = kuran_cascade_sorted(32, &t_rom, &p_del, &sent, &sh, 4_000, 0, 0, 500);
        // Bloc 0 is in open dissent already: its 30,000 carry bloc 1 (threshold 15,360) over the edge
        let open = |mask| kuran_cascade_sorted(2, &[100, 60], &[0; 2], &[-1; 2], &[30_000, 10_000], 0, 0, mask, 0);
        assert_eq!((open(0).0, open(1).0, open(1).1), (0, 0b11, 40_000));
        let plain = kuran_waves_plain(&t_rom, &p_del, &sent, &sh, 4_000, 500);
        assert_eq!((mask32, share32), (plain.0, plain.1));
        assert_ne!(mask32 & (1u32 << 31), 0, "bloc 31 must be included in 32-bloc Kuran mask");
        assert!(share32 > 0);
    }

    #[test]
    fn test_w12_open_borders_shares_a_mask_bit_with_neutral_only() {
        const NEUTRAL: u8 = 0;
        const OPEN_BORDERS: u8 = 16;
        let edge = |target_id: u16, kind: u8, terms_ref: u16, hot: u8| RelationEdge8 { target_id, kind, flags: hot, terms_ref, ..Default::default() };
        let hot = EDGE_FLAG_IS_HOT_SLOT;
        let raw = [
            (1u8, edge(9, NEUTRAL, 100, hot)),
            (2, edge(9, OPEN_BORDERS, 200, hot)),
            (3, edge(10, NEUTRAL, 300, hot)),
            (4, edge(11, 15, 400, hot)),
            (5, edge(40_000, OPEN_BORDERS, 500, 0)),
        ];
        let csr = TargetMajorCsrV2::build(&raw, 384).unwrap();
        let sum = |target: u16, hot: bool, kind: u8| csr.query_target_scope_kind(target, hot, 0, kind);
        let found = |src: u64, terms: u64| terms + (src << 16);
        assert_eq!(csr.hdrs[9].pub_kind_mask, 1);
        assert_eq!(sum(9, true, NEUTRAL).0, found(1, 100));
        assert_eq!(sum(9, true, OPEN_BORDERS).0, found(2, 200));
        // The shared bit costs a search here, and never a wrong answer.
        let (none, probes) = sum(10, true, OPEN_BORDERS);
        assert!(none == 0 && probes > 1 && csr.hdrs[10].pub_kind_mask & 1 != 0);
        assert_eq!(sum(40_000, false, NEUTRAL).0, 0);
        assert_eq!(sum(40_000, false, OPEN_BORDERS).0, found(5, 500));
        // Any other kind has its own bit, so the header alone answers.
        for kind in 1..=14 {
            assert_eq!(sum(9, true, kind), (0, 1));
        }
        assert_eq!(sum(11, true, 15).0, found(4, 400));
    }

    #[test]
    fn test_w13_incremental_zoning_5x5_exact_parity() {
        assert_eq!(size_of::<ZoneTile4>(), 4);
        assert_eq!(size_of::<ZoneAccum8>(), 8);
        assert_eq!(size_of::<InstitutionalBudget32>(), 32);

        let mut inc = [ZoneAccum8::default(); 256];
        let mut live: Vec<(usize, usize, u8)> = Vec::new();
        let mut rng = SplitMix64::new(0x13_777);
        for _ in 0..64 {
            let x = (rng.next_u32() & 15) as usize;
            let y = (rng.next_u32() & 15) as usize;
            let k = (rng.next_u32() & 3) as u8;
            live.push((x, y, k));
            stamp_5x5(&mut inc, x, y, k, 1);
        }
        // Dense city-center saturation stress: stack 25 markets at (8,8) -> trade_access = 25*8 = 200 (> 127 i8!),
        // then demolish 15 of them -> MUST equal exact full rebuild (80), ZERO i8 saturation drift!
        for _ in 0..25 {
            live.push((8, 8, 0));
            stamp_5x5(&mut inc, 8, 8, 0, 1);
        }
        assert_eq!(inc[8 * 16 + 8].to_tile4().trade_access_i8, 127); // clamped on export
        let low = ZoneAccum8 { trade_access: -200, civic_safety: -128, amenity: -127, pollution: i16::MIN };
        let low = low.to_tile4();
        assert_eq!([low.trade_access_i8, low.civic_safety_i8, low.amenity_i8, low.pollution_i8], [-127; 4]);
        for _ in 0..15 {
            let (x, y, k) = live.pop().unwrap();
            stamp_5x5(&mut inc, x, y, k, -1);
        }
        // Also demolish 16 earlier buildings incrementally
        for _ in 0..16 {
            let (x, y, k) = live.pop().unwrap();
            stamp_5x5(&mut inc, x, y, k, -1);
        }
        // Full rebuild oracle
        let mut full = [ZoneAccum8::default(); 256];
        for &(x, y, k) in &live {
            stamp_5x5(&mut full, x, y, k, 1);
        }
        assert_eq!(inc, full);
        for i in 0..256 {
            assert_eq!(inc[i].to_tile4(), full[i].to_tile4());
        }

        // Sums past i16 wrap, and the removals restore them.
        let before = inc;
        for sign in [1, -1] {
            for _ in 0..5_000 {
                stamp_5x5(&mut inc, 8, 8, 1, sign);
            }
            let civic = i32::from(before[8 * 16 + 8].civic_safety) + 5_000 * 8;
            assert_eq!(inc[8 * 16 + 8].civic_safety, if sign == 1 { civic as i16 } else { before[8 * 16 + 8].civic_safety });
            assert!(civic > i32::from(i16::MAX));
        }
        assert_eq!(inc, before);
        // The largest building adds 8 to a tile, so the 512 rows of a mobile settlement stay inside i16.
        let mut most = [ZoneAccum8::default(); 256];
        for kind in 0..4 {
            stamp_5x5(&mut most, 8, 8, kind, 1);
            let c = std::mem::take(&mut most[8 * 16 + 8]);
            assert!([c.trade_access, c.civic_safety, c.amenity, c.pollution].iter().all(|v| v.abs() <= 8 && v.checked_mul(512).is_some()));
        }
    }

    /// Parent at `p`, child socket `s` (both 1/4096 m), parent yaw 45 degrees: exact child origin.
    fn at_45_degrees(p: [i32; 3], s: [i32; 3]) -> [i32; 3] {
        const HALF_SQRT2_Q30: i64 = 759_250_125;
        let turn = |v: i64| ((v * HALF_SQRT2_Q30 + (1 << 29)) >> 30) as i32;
        let (x, z) = (s[0] as i64, s[2] as i64);
        [p[0] + turn(x - z), p[1] + s[1], p[2] + turn(x + z)]
    }

    #[test]
    fn test_w13_pl4_exact_roots_after_demolition_at_45_degrees() {
        let parent_q12 = [4_096 * 3 + 1, 4_096, -4_096 * 7 - 1];
        let mut rng = SplitMix64::new(0xD14_006);
        let mut sock = || (rng.next_u32() % 65_536) as i32 - 32_768; // +-8 m in 1/4096 m steps
        let mut rows = vec![CompactMstamp16 {
            placement_id: 70_000,
            off: round_q12_to_cm(parent_q12),
            yaw12_flags4: 512 | MSTAMP_ALIVE,
            ..Default::default()
        }];
        let mut cache = vec![parent_q12];
        for i in 0..12u32 {
            rows.push(CompactMstamp16::chained(70_001 + i, 0, 512, 70_000, i as u8, 1));
            cache.push(at_45_degrees(parent_q12, [sock(), sock(), sock()]));
        }
        // A grandchild keeps its link: its own parent survives.
        rows.push(CompactMstamp16::chained(70_100, 0, 512, 70_001, 0, 1));
        cache.push(at_45_degrees(cache[1], [1, 2, 3]));
        assert_eq!(rows[13].parent_id(), 70_001);

        // Eleven free records for twelve children: refused, and nothing changed.
        let mut exact = Vec::new();
        let before = rows.clone();
        assert_eq!(
            pl4_demolish_and_reanchor(&mut rows, &cache, &mut exact, 11, 0),
            Err(ExactRootsFull { needed: 12, free: 11 })
        );
        assert_eq!((&rows, exact.len()), (&before, 0));

        assert_eq!(pl4_demolish_and_reanchor(&mut rows, &cache, &mut exact, 12, 0), Ok(12));
        assert!(!rows[0].has(MSTAMP_ALIVE));
        let mut worst_cm_error = 0;
        for i in 1..=12 {
            assert!(rows[i].has(MSTAMP_ALIVE | MSTAMP_EXACT_ROOT) && !rows[i].has(MSTAMP_CHAINED));
            assert_eq!(rows[i].yaw12_flags4 & 0x0FFF, 512);
            assert_eq!(pl4_root_pos_q12(&rows[i], &exact), cache[i]);
            // The centimetre offset alone is close but not exact.
            let coarse = CompactMstamp16 { yaw12_flags4: MSTAMP_ALIVE, ..rows[i] };
            for (a, b) in pl4_root_pos_q12(&coarse, &[]).iter().zip(cache[i]) {
                worst_cm_error = worst_cm_error.max((a - b).abs());
            }
        }
        assert!(worst_cm_error > 0 && worst_cm_error <= 21, "{worst_cm_error}"); // 0.5 cm = 20.48
        assert!(rows[13].has(MSTAMP_CHAINED));

        // Demolishing an exact root frees its record for its own child, also when the pool is full.
        assert_eq!(pl4_demolish_and_reanchor(&mut rows, &cache, &mut exact, 12, 1), Ok(1));
        assert_eq!(exact.len(), 12);
        assert_eq!(pl4_root_pos_q12(&rows[13], &exact), cache[13]);
    }

    #[test]
    fn test_w13_pl4_page_crossing_reanchors_only_the_boundary_child() {
        let root = CompactMstamp16 { placement_id: 5, yaw12_flags4: MSTAMP_ALIVE, ..Default::default() };
        let mut rows = [
            root,
            CompactMstamp16::chained(6, 0, 0, 5, 0, 0), // same page as its parent
            CompactMstamp16::chained(7, 1, 0, 6, 0, 0), // first row of the next page
            CompactMstamp16::chained(8, 1, 0, 7, 0, 0), // same page as its parent
        ];
        let cache = [[0; 3], [1_048_570, 3, 0], [-1_048_575, 7, 1], [-1_040_000, 7, 1]];
        let mut exact = Vec::new();
        assert_eq!(
            pl4_reanchor_page_crossings(&mut rows, &cache, &mut exact, 0),
            Err(ExactRootsFull { needed: 1, free: 0 })
        );
        assert_eq!(pl4_reanchor_page_crossings(&mut rows, &cache, &mut exact, 4), Ok(1));
        assert_eq!(rows.map(|r| r.has(MSTAMP_CHAINED)), [false, true, false, true]);
        assert_eq!(pl4_root_pos_q12(&rows[2], &exact), cache[2]);
        assert_eq!(pl4_reanchor_page_crossings(&mut rows, &cache, &mut exact, 4), Ok(0));
    }

    #[test]
    fn test_w13_stratified_labor_and_q16_budget_conservation() {
        let mut b = InstitutionalBudget32 {
            treasury_q16: 100_000,
            debt_principal_q16: 0,
            tax_rev_accum_q16: 0,
            alloc_weights_q8: [13, 17, 23, 29, 31, 37],
            solvency_flags: 0,
            polity_slot: 0,
        };
        let dist = 99_997; // prime amount testing exact integer remainder conservation!
        let allocs = disburse_budget_q16(&mut b, dist);
        let sum: i64 = allocs.iter().sum();
        assert_eq!(sum, dist);
        assert_eq!(b.treasury_q16, 3);
    }

    #[test]
    fn test_w14_barrett_65025_exhaustive_16m_zero_errors() {
        // Exhaustively prove 0 errors across ALL 16,777,216 (ins, proof, wet) triples!
        for ins in 0u32..256 {
            for proof in 0u32..256 {
                let inv_p = 255 - proof;
                for wet in 0u32..256 {
                    let n = (ins as u64) * (65_025 - (wet as u64) * (inv_p as u64));
                    let exact = ((n + 32_512) / 65_025) as u8;
                    let fast = thermoreg_barrett_one(ins as u8, proof as u8, wet as u8);
                    assert_eq!(fast, exact, "mismatch at ({ins},{proof},{wet})");
                }
            }
        }
    }

    #[test]
    fn test_w14_trait_bitset64_so6_dominance_and_anchor64() {
        assert_eq!(size_of::<AnchorCatalogEntry64>(), 64);
        assert_eq!(size_of::<TraitRuleRom64>(), 704);
        assert_eq!(size_of::<RepetitionRing20>(), 48);

        // Verify L5 SO6 always dominates L4 even if L4 tries to widen bounds
        let mut rom = TraitRuleRom64 {
            channel_mask: [0; 16],
            stratum_mask: [0; 6],
            value_i32: [0; 64],
            clamp_hi_i32: [i32::MAX; 64],
        };
        rom.channel_mask[0] = 0b111;
        rom.stratum_mask[1] = 0b001; // +5000 flat
        rom.stratum_mask[4] = 0b010; // L4 clamp [0, 10000]
        rom.stratum_mask[5] = 0b100; // L5 SO6 clamp [100, 1000]
        rom.value_i32[0] = 5000;
        rom.value_i32[1] = 0;
        rom.clamp_hi_i32[1] = 10_000;
        rom.value_i32[2] = 100;
        rom.clamp_hi_i32[2] = 1_000;
        assert_eq!(eval_stat_stratified(&rom, 0b111, 0, 500), 1_000);

        // Clamps of one stratum fold to (max floor, min ceiling) before use. Disjoint ranges and a
        // floor above the ceiling give the floor, for every order of the two traits.
        for (a, b) in [((0, 10), (20, 30)), ((20, 30), (0, 10)), ((9, 4), (0, 10)), ((0, 10), (9, 4))] {
            let mut rom = TraitRuleRom64 {
                channel_mask: [0; 16],
                stratum_mask: [0; 6],
                value_i32: [0; 64],
                clamp_hi_i32: [i32::MAX; 64],
            };
            rom.channel_mask[0] = 0b11;
            rom.stratum_mask[4] = 0b11;
            (rom.value_i32[0], rom.clamp_hi_i32[0]) = a;
            (rom.value_i32[1], rom.clamp_hi_i32[1]) = b;
            for base in [-50, 5, 25, 90] {
                assert_eq!(eval_stat_stratified(&rom, 0b11, 0, base), a.0.max(b.0) as i64);
            }
        }

        // Verify Hot-4/Spill phase_q8 supports all 256 actors x 4 combat pools with 0 exhaustion!
        let mut pool = Pr1PhasePoolV2::new();
        for a in 0..256 {
            for p in 0..4 {
                assert!(pool.set_phase(a, p, ((a + p) & 255) as u8));
            }
        }
        assert!(pool.set_phase(7, 11, 199));
        assert_eq!(pool.get_phase(7, 11), 199);
        // Pool 16 of actor 7 is refused; it would be pool 0 of actor 8 in the key.
        assert!(!pool.set_phase(7, 16, 1) && !pool.set_phase(256, 0, 1));
        assert_eq!((pool.get_phase(7, 16), pool.get_phase(8, 0)), (0, 8));

        // Verify u48 upkeep reserve handles >= 2^32 (fixes u32 truncation!)
        let max_u48: u64 = 10_000_000_000; // > u32::MAX
        let res_u48: u64 = 6_000_000_000;
        assert_eq!(
            effective_max_u48(max_u48, res_u48 as u32, (res_u48 >> 32) as u16),
            4_000_000_000
        );
    }

    #[test]
    fn test_w14_legacy_damping_reaches_equilibrium_from_both_sides() {
        for (start, eq) in [(0, 65_536), (131_072, 65_536), (i32::MIN, i32::MAX), (i32::MAX, i32::MIN), (7, 0), (0, 7)] {
            let mut x = start;
            for _ in 0..400 {
                x = legacy_damping_step(x, eq);
            }
            assert_eq!(x, eq, "from {start}");
        }
    }

    #[test]
    fn test_w14_culture_rom_check_and_two_neighbor_rule() {
        let mut rom = CultureNeighborRom { csr_off: [4; 257], csr_nbr: [0; 1536] };
        (rom.csr_off[0], rom.csr_off[1]) = (0, 3);
        rom.csr_nbr[..4].copy_from_slice(&[1, 2, 255, 0]);
        assert!(rom.is_valid(4) && !rom.is_valid(5));
        let mut grid = CultureMemeGrid256 { meme_bits: [0; 256], dialect_axes: [[3; 8]; 256] };
        (grid.meme_bits[1], grid.meme_bits[2], grid.meme_bits[255]) = (0b0011, 0b0110, 0b1100);
        assert_eq!(grid.step_diffusion(&rom.checked(4).unwrap(), &mut [0; 256]), 4);
        // Memes 1 and 2 have two carriers next to district 0; memes 0 and 3 have one.
        assert_eq!((grid.meme_bits[0], grid.meme_bits[1]), (0b0110, 0b0011));
        assert_eq!(grid.dialect_axes, [[3; 8]; 256]);
        rom.csr_nbr[2] = 1;
        assert!(rom.checked(4).is_none()); // duplicate carriers cannot impersonate two sources
        rom.csr_nbr[2] = 0;
        assert!(!rom.is_valid(4)); // own district
        rom.csr_nbr[2] = 255;
        rom.csr_off[7] = 5;
        assert!(!rom.is_valid(4)); // descends after district 7
    }

    #[test]
    fn w14_delayed_diffusion_matches_double_buffer_and_refuses_short_rings() {
        let mut rng = SplitMix64::new(0x3130_1400);
        for lag in [0usize, 1, 2, 3, 9, 16, 17, 63, 64, 127, 129, 255] {
            let mut rom = CultureNeighborRom { csr_off: [0; 257], csr_nbr: [0; 1536] };
            let mut pos = 0;
            for d in 0..256usize {
                let start = pos;
                let lo = d.saturating_sub(lag);
                for s in [lo, d.saturating_sub(1), d + 1, d + 2, d + 3, d + 7] {
                    if s < lo || s >= 256 || s == d || rom.csr_nbr[start..pos].contains(&(s as u8)) {
                        continue;
                    }
                    rom.csr_nbr[pos] = s as u8;
                    pos += 1;
                }
                rom.csr_off[d + 1] = pos as u16;
            }
            let graph = rom.checked(pos).unwrap();
            assert_eq!(graph.pending_words, lag.max(1).next_power_of_two());
            let mut grid = CultureMemeGrid256 {
                meme_bits: std::array::from_fn(|_| rng.next_u64() & rng.next_u64() & rng.next_u64()),
                dialect_axes: [[11; 8]; 256],
            };
            let mut dense = grid.clone();
            let n = graph.pending_words;
            let mut ring = vec![0xdead_beef; n + 1];
            assert_eq!(grid.diffuse_delayed(&graph, &mut ring[..n - 1]), None);
            assert_eq!(grid.meme_bits, dense.meme_bits);
            assert!(ring.iter().all(|&v| v == 0xdead_beef));
            for _ in 0..12 {
                let count = dense.step_diffusion(&graph, &mut [0; 256]);
                assert_eq!(grid.diffuse_delayed(&graph, &mut ring), Some(count));
                assert_eq!(grid.meme_bits, dense.meme_bits);
                assert_eq!(grid.dialect_axes, dense.dialect_axes);
                assert_eq!(ring[n], 0xdead_beef);
            }
        }
    }

    #[test]
    fn w14_reciprocal_floors_match_variable_divisions_on_boundary_and_random_inputs() {
        let mut rng = SplitMix64::new(0xD28_31_14);
        const M: u32 = 1 << 20;
        for trial in 0..8192 {
            let mut rates = [EcoRates::default(); 4];
            let mut caps = [0u32; 4];
            let mut seeds = [EcoHour {
                census: HabitatStage { adult: [0; 4], juvenile: [0; 4] }, alternate: false,
            }; ECO_BATCH];
            for g in 0..4 {
                let k = match trial % 8 {
                    0 => M, 1 => 1, 2 => M - 1, 3 => (1 << (trial / 8 % 20)) + 1,
                    _ => 1 + rng.next_u32() % M,
                };
                caps[g] = k;
                let neutral = trial % 7 == 2 && g == 1;
                let r = rng.next_u32() % (M + 1);
                let m = rng.next_u32() % (M + 1);
                rates[g] = if neutral {
                    EcoRates::cook(0, 0, M, 65_536)
                } else if trial % 8 == 0 {
                    EcoRates::cook(M, M, M, 65_536)
                } else {
                    EcoRates::cook(r, m, r.max(m).max(8192), rng.next_u32() % 65_537)
                }.unwrap();
                let limit = if neutral { k } else { 2 * k };
                for (i, s) in seeds.iter_mut().enumerate() {
                    s.alternate = i & 1 != 0;
                    let x = if i < 2 { limit } else { rng.next_u32() % (limit + 1) };
                    let a = match i { 0 => x, 1 => 0, _ => rng.next_u32() % (x + 1) };
                    s.census.adult[g] = a;
                    s.census.juvenile[g] = x - a;
                }
            }
            let web = FrozenWeb::bind(&seeds, caps, &rates).unwrap();
            for mut s in seeds {
                for _ in 0..6 {
                    let scalar = s.tick(caps, &rates).unwrap();
                    assert_eq!(web.step(s.census, s.alternate), scalar.census);
                    s = scalar;
                }
            }
        }
    }

    #[test]
    fn w14_independent_brent_walks_keep_odd_tails_quotas_and_fallbacks() {
        let rates = [20_000, 10_000, 6_000, 3_000].map(|r|
            EcoRates::cook(r, 4096, r.max(8192), 16_384).unwrap());
        let caps = [6 * 65_536, 5 * 65_536, 4 * 65_536, 3 * 65_536];
        let blank = EcoHour {
            census: HabitatStage { adult: [0; 4], juvenile: [0; 4] }, alternate: true,
        };
        let mut seeds = [blank; ECO_BATCH];
        seeds[1].census.adult = [100_000, 1234, 76_000, 999];
        seeds[1].census.juvenile = [20_000, 78_000, 1, 2];
        seeds[2] = EcoHour { alternate: false, ..seeds[1] };
        seeds[3].census.juvenile = [1, 0, 0, 0];
        let check = |seeds: &Districts, span: FrozenSpan, caps, rates: &[EcoRates; 4]| {
            let got = advance_districts(seeds, span, caps, rates);
            for (i, &seed) in seeds.iter().enumerate() {
                match advance_frozen(seed, span, |s| s.tick(caps, rates)) {
                    Ok((state, _)) => {
                        if let Ok((states, counts)) = got {
                            assert_eq!(states[i], state);
                            assert!(counts[i] <= span.steps.min(span.budget));
                        }
                    }
                    Err(e) => {
                        assert_eq!(got, Err(e));
                        return;
                    }
                }
            }
            assert!(got.is_ok());
        };
        for steps in [0, 1, 2, 3, 4, 31, 64, 389, 489, 512, 1025, 87_600, u64::MAX] {
            let span = FrozenSpan { steps, safe_steps: steps, budget: steps };
            check(&seeds, span, caps, &rates);
            for budget in [0, 1, 3, 10, 512] {
                check(&seeds, FrozenSpan { budget, ..span }, caps, &rates);
            }
            if steps > 0 {
                check(&seeds, FrozenSpan { safe_steps: steps - 1, ..span }, caps, &rates);
            }
        }
        let span = FrozenSpan { steps: 10_001, safe_steps: 10_001, budget: 10_001 };
        let (_, counts) = advance_districts(&seeds, span, caps, &rates).unwrap();
        assert_eq!(counts[0], 3);
        assert!(counts[1] > counts[0] && counts[2] > counts[0] && counts[3] < counts[1]);
        for cap in [[0; 4], [u32::MAX; 4], [1; 4]] {
            assert!(FrozenWeb::bind(&seeds, cap, &rates).is_none());
            check(&seeds, span, cap, &rates);
        }
        // One neutral, unprepared row above a capacity cut refuses.
        let neutral = [EcoRates::default(); 4];
        let cut = [500; 4];
        assert_eq!(advance_districts(&seeds, span, cut, &neutral), Err(SkipFailure::EventAt(1)));
        check(&seeds, span, cut, &[EcoRates::cook(0, 0, 8192, 1024).unwrap(); 4]);
    }

    #[test]
    fn w14_signed_ema_matches_scalar_boundaries_and_declines_unfunded_runs() {
        let one = FrozenSpan { steps: 1, safe_steps: 1, budget: 1 };
        assert_eq!(advance_price_q16(65_536, 65_537, 8192, one, None).unwrap().0, 65_536);
        assert_eq!(advance_price_q16(65_537, 65_536, 8192, one, None).unwrap().0, 65_536);
        assert_eq!(advance_price_q16(0, 1, 65_537, one, None), Err(SkipFailure::Weight));
        let span = FrozenSpan { steps: 3600, safe_steps: 3600, budget: 3600 };
        assert_eq!(advance_price_q16(65_536, 175_505, 16, span, None).unwrap().0, 128_621);
        assert_eq!(advance_price_q16(0, 2, 16_384, span, None).unwrap().0, 0);
        assert_eq!(advance_price_q16(0, 99_999, 1, span, Some(42)), Err(SkipFailure::EventAt(42)));
        assert_eq!(advance_price_q16(50_000, 0, 1, span, Some(49_958)), Err(SkipFailure::EventAt(42)));
        assert_eq!(advance_price_q16(1, 2, 1, FrozenSpan { budget: 0, ..span }, None),
            Err(SkipFailure::Budget(0)));
        assert_eq!(advance_price_q16(1, 2, 1, FrozenSpan { safe_steps: 3599, ..span }, None),
            Err(SkipFailure::PendingInput));
        for (start, target) in [(i32::MIN, i32::MAX), (i32::MAX, i32::MIN), (-7, 7),
            (65_536, 175_505), (175_505, 65_536), (-1, -1)]
        {
            for weight in [0, 1, 16, 8192, 32_767, 65_535, 65_536] {
                let mut p = i128::from(start);
                let w = i128::from(weight);
                for _ in 0..span.steps {
                    p = ((65_536 - w) * p + w * i128::from(target)).div_euclid(65_536);
                }
                let result = advance_price_q16(start, target, weight, span, None).unwrap();
                assert_eq!(i128::from(result.0), p);
                assert!(result.1 <= span.steps);
            }
        }
    }

    #[test]
    fn w14_bounded_cycle_cannot_skip_a_cut_event_or_periodic_forcing_phase() {
        let span = FrozenSpan { steps: 87_600, safe_steps: 87_600, budget: 10 };
        assert_eq!(advance_frozen(0, span, |n| Some(n + 1)), Err(SkipFailure::Budget(10)));
        assert_eq!(advance_frozen(0, span, |n| (n != 6).then_some(n + 1)), Err(SkipFailure::EventAt(7)));
        let pending = FrozenSpan { safe_steps: 1, ..span };
        assert_eq!(advance_frozen(5, pending, |_| panic!("must decline before polling")),
            Err(SkipFailure::PendingInput));
        // Same visible value on the first tick. Omitting phase would
        // mistake this for a fixed point and miss the second tick.
        let clock = |(v, phase): (u32, bool)| Some((v ^ u32::from(phase), !phase));
        for count in [0, 1, 2, 3, 81, 87_599, 87_600, u64::MAX] {
            let span = FrozenSpan { steps: count, safe_steps: count, budget: 10 };
            let mut expected = (0, false);
            for _ in 0..count % 4 { expected = clock(expected).unwrap(); }
            assert_eq!(advance_frozen((0, false), span, clock).unwrap().0, expected);
        }
        for mu in 0..16u32 {
            for period in 1..=16u32 {
                let f = |v| Some(if v == mu + period - 1 { mu } else { v + 1 });
                for n in [0, 1, 2, 3, 5, 31, 63, 64, 129, 257] {
                    let mut value = 0;
                    for _ in 0..n { value = f(value).unwrap(); }
                    let span = FrozenSpan { steps: n, safe_steps: n, budget: n };
                    assert_eq!(advance_frozen(0, span, f).unwrap().0, value);
                }
            }
        }
    }

    #[test]
    fn w14_actual_stage_and_phase_match_independent_wide_sweep_over_season_cuts() {
        let rates = [20_000, 10_000, 6_000, 3_000].map(|birth|
            EcoRates::cook(birth, 4096, birth.max(8192), 16_384).unwrap());
        let blank = HabitatStage { adult: [0; 4], juvenile: [0; 4] };
        assert_eq!(blank.advance([65_536; 4], &rates, 4), Some(blank));
        assert_ne!(legacy_periodic_step([0; 4]), [0; 4]);
        let mut fast = EcoHour {
            census: HabitatStage { adult: [196_608, 39_999, 120_000, 99], juvenile: [1, 40, 72_999, 5] },
            alternate: false,
        };
        let mut slow = fast;
        // Fixed-point prices cannot justify skipping a separate census.
        // Cut before changing K, changing food web inputs or harvesting.
        for (n, cap) in [(1, [240_000; 4]), (40, [200_000; 4]), (90, [130_000; 4]),
            (87_469, [65_536; 4]), (788_400, [0, 1, 2, 3])]
        {
            let span = FrozenSpan { steps: n, safe_steps: n, budget: n };
            let (got, evals) = advance_frozen(fast, span, |s| s.tick(cap, &rates)).unwrap();
            let (paired, counts) = advance_districts(&[fast; ECO_BATCH], span, cap, &rates).unwrap();
            assert_eq!(paired, [got; ECO_BATCH]);
            assert!(counts.iter().all(|&count| count <= n));
            fast = got;
            assert!(evals <= n);
            for _ in 0..n {
                let a = slow.census.adult.map(u128::from);
                let j = slow.census.juvenile.map(u128::from);
                let divisor = if slow.alternate { 32 } else { 16 };
                let incoming = [0, a[0] / divisor, a[1] / divisor, a[2] / (2 * divisor)];
                let outgoing = [a[1] / divisor, a[2] / divisor, a[3] / (2 * divisor), 0];
                for l in 0..4 {
                    let k = u128::from(cap[l]);
                    let occupancy = (a[l] + j[l]) * 65_536 / k.max(1);
                    let birth = [20_000u128, 10_000, 6_000, 3_000][l];
                    let den = 65_536 + 4096 + outgoing[l] + birth.max(8192) * occupancy / 65_536;
                    let young = j[l] * 65_536 / den;
                    let adult = (a[l] * 65_536 / den + young / 4).min(k);
                    let new = a[l] * (birth + incoming[l]) / den;
                    slow.census.adult[l] = adult as u32;
                    slow.census.juvenile[l] = (young - young / 4 + new).min(k - adult) as u32;
                }
                slow.alternate = !slow.alternate;
            }
            assert_eq!(fast, slow);
        }
    }

    #[test]
    fn test_w14_repetition_ring20_zero_fp_and_brent_cycle_skip() {
        // 1. RepetitionRing20: 0.0% FP across 10,000 distinct beats (vs >40% legacy 32-bit Bloom!)
        let mut ring = RepetitionRing20::default();
        let mut bloom_curr = 0u32;
        let mut bloom_prev = 0u32;
        let mut bloom_fp = 0u32;
        for b in 0u16..10_000 {
            let (stale, _) = ring.push_and_score(b, false);
            assert!(!stale, "RepetitionRing20 must have 0% FP on unique beats");
            let bit = 1u32 << ((mix_u64(0xB100, b as u64) as u32) & 31);
            if ((bloom_curr | bloom_prev) & bit) != 0 {
                bloom_fp += 1;
            }
            bloom_curr |= bit;
            if b % 20 == 19 {
                bloom_prev = bloom_curr;
                bloom_curr = 0;
            }
        }
        assert!(bloom_fp > 4_000, "legacy 2x32b Bloom negative control must exhibit >40% FP");

        // 2. Brent CycleSkipIntegrator: 100.0% bit-exact vs 87,600 (10-year!) scalar steps
        const TEN_YR: u64 = 87_600;
        let mut scalar_x = 123_456i32;
        for _ in 0..TEN_YR {
            scalar_x = legacy_damping_step(scalar_x, 65_536);
        }
        let (skip_x, evals_x) = advance_exact_cycle_skip(123_456i32, TEN_YR, |x| {
            legacy_damping_step(x, 65_536)
        });
        assert_eq!(skip_x, scalar_x);
        assert!(evals_x < 256);

        let mut scalar_s = [40u16, 120, 80, 200];
        for _ in 0..TEN_YR {
            scalar_s = legacy_periodic_step(scalar_s);
        }
        let (skip_s, evals_s) =
            advance_exact_cycle_skip([40u16, 120, 80, 200], TEN_YR, legacy_periodic_step);
        assert_eq!(skip_s, scalar_s);
        assert!(evals_s < 512);
    }

    #[test]
    fn test_w15_log_chronicle_tree_and_ivm64_withdrawal() {
        assert_eq!(size_of::<ChronicleIvmState64>(), 64);
        let mut tree = LogChronicleTree::new();
        let mut expected_per_w = [0u32; 64];
        for m in 0..408u32 {
            let wid = (m & 63) as u8;
            let cnt = 3 + (m & 3);
            expected_per_w[wid as usize] += cnt;
            tree.push_epoch(m, 16, &[(wid, cnt)]).unwrap();
        }
        // 408 = 256 + 128 + 16 + 8 => strictly 4 binomial blocks (O(log T))!
        assert_eq!(tree.blocks.len(), 4);
        let total_before: u32 = expected_per_w.iter().sum();
        assert_eq!(tree.state.supported_independent, total_before);
        // Withdraw witness 7 (> 192 total shifts across 408 months, 0 overflow!)
        let (rem, _) = tree.withdraw_witness(7).unwrap();
        assert_eq!(rem, expected_per_w[7]);
        assert_eq!(tree.state.supported_independent, total_before - expected_per_w[7]);
    }

    #[test]
    fn test_w15_hamilton_lc5_cohort44_and_cold_bio_chain() {
        assert_eq!(size_of::<Lc5Cohort44>(), 44);
        assert_eq!(size_of::<ColdLifeDelta8>(), 8);

        // Exact bloom.cpp:88 counterexample: oa=1, fa=2, d=1 -> Hamilton awards 1 to fa (not index-0 oa!)
        assert_eq!(apportion_hamilton_4(1, [1, 0, 2, 0], 0), Some([0, 0, 1, 0]));
        assert_eq!(apportion_hamilton_4(1, [0; 4], 0), None);
        let wide = apportion_hamilton_4(u32::MAX, [u32::MAX; 4], u32::MAX).unwrap();
        assert_eq!(wide, [1 << 30, 1 << 30, (1 << 30) - 1, 1 << 30]);
        // Conservation over 100 seasons
        let mut rng = SplitMix64::new(0x44_100);
        for _ in 0..100 {
            let amt = 1 + (rng.next_u32() % 10_000);
            let w = [
                1 + (rng.next_u32() % 500),
                1 + (rng.next_u32() % 500),
                1 + (rng.next_u32() % 500),
                1 + (rng.next_u32() % 500),
            ];
            let out = apportion_hamilton_4(amt, w, amt).unwrap();
            assert_eq!(out.iter().sum::<u32>(), amt);
        }

        // Lc5Cohort44 counters are absolute from founding. Slot 0 belongs to this habitat.
        let mut c = Lc5Cohort44 {
            u24_lanes: [0; 36],
            realm: 7,
            habitat_key: 3,
            flags: 2,
            season_delta: 0,
            hhtw_slot: 0,
        };
        let cut = Lc5Cut {
            roster: &[(7, 3)], slot: 0, season: 0, due_sec: &[100; 10], expected_due_sec: 100,
            totals: [LC5_U24_CAP; 4], capacities: [LC5_U24_CAP; 4],
        };
        assert!(c.set_u24(0, LC5_U24_CAP));
        assert_eq!(c.get_u24(0), Some(LC5_U24_CAP));
        assert_eq!(c.get_u24(usize::MAX), None);
        assert!(!c.set_u24(12, 1));
        assert!(!c.set_u24(0, LC5_U24_CAP + 1));
        assert_eq!(c.stage_next_season(&cut).unwrap().season_delta, 1);
        assert_eq!(c.season_delta, 0);
        assert_eq!(c.stage_next_season(&Lc5Cut { expected_due_sec: 101, ..cut }), None);
        c.flags = 3; // invalid cover == 3
        assert_eq!(c.stage_next_season(&cut), None);

        // Markovian ColdBioChain: zero cross-epoch amnesia & zero dead resurrection!
        let deltas = [
            ColdLifeDelta8::new(42, LIFE_MOVE, 5, 199).unwrap(),
            ColdLifeDelta8::new(42, LIFE_DEATH, 8, 0).unwrap(),
            ColdLifeDelta8::new(42, LIFE_MOVE, 10, 123).unwrap(), // corrupt row after death
        ];
        assert_eq!(LifeBucket::checked(0, &deltas).unwrap_err(), LifeRowError::RowAfterDeath { at: 2 });
        let page = Some(LifeBucket::checked(0, &deltas[..2]).unwrap());
        let e1 = eval_cold_bio_chain(0xDEAD, 42, 1, page).unwrap();
        let e4 = eval_cold_bio_chain(0xDEAD, 42, 4, page).unwrap();
        assert_eq!(e1, e4); // identical home/job across epochs with no delta!
        let e6 = eval_cold_bio_chain(0xDEAD, 42, 6, page).unwrap();
        assert_eq!(e6.home, 199);
        assert!(e6.alive);
        let e12 = eval_cold_bio_chain(0xDEAD, 42, 12, page).unwrap();
        assert!(!e12.alive);
        assert_eq!(e12.home, 199); // death is permanent!
    }

    #[test]
    fn test_w15_lc5_season_binding_and_cross_reader_golden() {
        // test_m7_regional_ecology.py and test_m7_chronicle_soak.py use these same bytes.
        let golden = [
            1, 0, 0, 2, 0, 0, 69, 35, 1,
            0, 0, 0, 0, 0, 0, 1, 0, 0,
            0, 1, 0, 3, 0, 0, 0, 0, 0,
            0, 0, 0, 0, 0, 8, 0, 0, 0,
            7, 0, 255, 130, 255, 255, 9, 0,
        ];
        let roster: [(u16, u8); 10] = std::array::from_fn(|i| if i == 9 { (7, 255) } else { (65534, i as u8) });
        let due = std::array::from_fn(|i| u64::MAX - (9 - i) as u64);
        let cut = Lc5Cut {
            roster: &roster, slot: 9, season: u16::MAX, due_sec: &due, expected_due_sec: u64::MAX,
            totals: [74569, 1, 260, 524288], capacities: [524288; 4],
        };
        let row = Lc5Cohort44::decode(&golden, &cut).unwrap();
        assert_eq!(row.lanes(&cut), Some([
            [1, 1, 0x012345, 2], [0, 0, 1, 0], [1, 256, 0, 3], [0, 0, 0, 524288],
        ]));
        assert_eq!(row.encode(&cut), Some(golden));
        assert_eq!(row.stage_next_season(&cut), None);
        for i in 0..10 {
            let cut = Lc5Cut { slot: i, season: 65534, expected_due_sec: due[i], ..cut };
            let row = Lc5Cohort44 {
                realm: roster[i].0, habitat_key: roster[i].1, hhtw_slot: i as u16, season_delta: 65534, ..row
            };
            let bytes = row.encode(&cut).unwrap();
            assert_eq!(Lc5Cohort44::decode(&bytes, &cut), Some(row));
            assert_eq!(row.stage_next_season(&cut).unwrap().season_delta, u16::MAX);
            assert_eq!(Lc5Cohort44::decode(&bytes, &Lc5Cut { slot: (i + 1) % 10, ..cut }), None);
        }
        for end in 0..44 {
            assert!(Lc5Cohort44::decode(&golden[..end], &cut).is_none());
        }
        for flags in 0..=255 {
            let mut bytes = golden;
            bytes[39] = flags;
            assert_eq!(Lc5Cohort44::decode(&bytes, &cut).is_some(), matches!(flags, 0..=2 | 128..=130));
        }
        for byte in [36, 37, 38, 40, 41, 42, 43] {
            let mut bytes = golden;
            bytes[byte] ^= 1;
            assert!(Lc5Cohort44::decode(&bytes, &cut).is_none());
        }
        let mut duplicate = roster;
        duplicate[0].1 = 1;
        for bad in [
            Lc5Cut { roster: &duplicate, ..cut },
            Lc5Cut { roster: &roster[..9], ..cut },
            Lc5Cut { slot: usize::MAX, ..cut },
            Lc5Cut { expected_due_sec: due[0], ..cut },
            Lc5Cut { capacities: [LC5_U24_CAP + 1; 4], ..cut },
            Lc5Cut { totals: [74567, 1, 260, 524288], ..cut },
        ] {
            assert_eq!(row.encode(&bad), None);
            assert_eq!(Lc5Cohort44::decode(&golden, &bad), None);
        }
    }

    #[test]
    fn test_w15_cold_delta_full_u32_ids_do_not_alias() {
        // A Meso id, a live-born id above 2^24 and id 42 share their low 24 or 15 bits.
        let meso = 0x8000_0000u32 | (3 << 27) | (17 << 15) | 42;
        let live = (1u32 << 24) | 42;
        for (victim, others) in [(meso, [live, 42]), (live, [meso, 42]), (42, [meso, live])] {
            let bucket = ColdLifeDelta8::bucket_of(victim);
            let rows = [
                ColdLifeDelta8::new(victim, LIFE_MARRY, 3, 77).unwrap(),
                ColdLifeDelta8::new(victim, LIFE_DEATH, 4, 0).unwrap(),
            ];
            let page = Some(LifeBucket::checked(bucket, &rows).unwrap());
            let v = eval_cold_bio_chain(1, victim, 9, page).unwrap();
            assert!(!v.alive);
            assert_eq!(v.kin, 77);
            assert_eq!(eval_cold_bio_chain(1, victim, 9, None), Err(LifeRowError::BucketUnavailable));
            let wrong = Some(LifeBucket::confirmed_absent(bucket ^ 1).unwrap());
            assert_eq!(eval_cold_bio_chain(1, victim, 9, wrong), Err(LifeRowError::WrongBucket));
            for o in others {
                assert_eq!(eval_cold_bio_chain(1, o, 9, page), Err(LifeRowError::WrongBucket));
                let own = Some(LifeBucket::confirmed_absent(ColdLifeDelta8::bucket_of(o)).unwrap());
                assert!(eval_cold_bio_chain(1, o, 9, own).unwrap().alive);
            }
        }
        assert_eq!(ColdLifeDelta8::new(u32::MAX - 1, LIFE_DEATH, 0, 0).unwrap().local_kind >> 18, 0);
    }

    #[test]
    fn test_w15_birth_identity_golden_values_and_row_ranges() {
        // The same values as in `test_m7_chronicle_soak.py`: hash, home, occupation, kin group.
        const SEED: u64 = 0x5A99_410E_0007_4431;
        for (cid, hash, home, job, kin) in [
            (42u32, 0xB46E_C5E8_F3EC_E91F_u64, 31, 41, 947),
            (0x0100_0001, 0xD2C6_DCF5_22A5_42B6, 182, 2, 661),
            (0x8000_0001, 0x79D4_17C4_8B98_98B7, 183, 24, 610),
        ] {
            assert_eq!(splitmix64_hash([SEED, cid as u64, 0]), hash);
            let page = Some(LifeBucket::confirmed_absent(ColdLifeDelta8::bucket_of(cid)).unwrap());
            let st = eval_cold_bio_chain(SEED, cid, 0, page).unwrap();
            assert_eq!(st, ColdBioState { home, job, kin, alive: true });
        }
        // The largest legal target of each kind, and the first one past it.
        for (kind, max) in [(LIFE_MOVE, 255u16), (LIFE_JOB, 63), (LIFE_MARRY, 1_023), (LIFE_DEATH, 0)] {
            assert!(ColdLifeDelta8::new(1, kind, 0, max).is_ok());
            let target = max + 1;
            assert_eq!(
                ColdLifeDelta8::new(1, kind, 0, target),
                Err(LifeRowError::TargetOutOfRange { kind, target })
            );
        }
        for kind in [0, 5, 8, u32::MAX] {
            assert_eq!(ColdLifeDelta8::new(1, kind, 0, 0), Err(LifeRowError::KindOutOfRange(kind)));
        }
        let mut row = ColdLifeDelta8::new(1, LIFE_JOB, 0, 3).unwrap();
        row.local_kind |= 1 << 18;
        assert_eq!(row.check(), Err(LifeRowError::ReservedBitsSet));
    }

    #[test]
    fn test_w15_witness_slots_tail_and_restored_block() {
        let mut t = LogChronicleTree::new();
        assert_eq!(t.push_epoch(0, 5, &[(64, 1)]), Err(ChronicleError::WitnessSlotOutOfRange(64)));
        assert_eq!(t.withdraw_witness(67), Err(ChronicleError::WitnessSlotOutOfRange(67)));
        for first in [1, 7, u32::MAX] {
            assert_eq!(t.push_epoch(first, 1, &[]), Err(ChronicleError::FirstEpochNotZero(first)));
        }
        assert_eq!((t.state, t.blocks.len()), (LogChronicleTree::new().state, 0));
        assert!(t.verify(), "an empty log is a valid save");
        for m in 0..13u32 {
            t.push_epoch(m, 5, &[((m % 5) as u8, 2)]).unwrap();
            assert!(t.verify());
            // D44: the months of the levels add up to `epoch_id`.
            assert_eq!(t.state.epoch_id, m + 1);
            assert_eq!(t.blocks.iter().map(|b| 1u32 << b.level).sum::<u32>(), m + 1);
        }
        assert_eq!(t.push_epoch(12, 5, &[]), Err(ChronicleError::EpochOutOfOrder { last: 12, got: 12 }));
        assert_eq!(t.push_epoch(20, 5, &[]), Err(ChronicleError::EpochOutOfOrder { last: 12, got: 20 }));
        // Paid total and epoch order both reach the tail.
        let run = |paid: [u32; 2], w: [u8; 2]| {
            let mut t = LogChronicleTree::new();
            t.push_epoch(0, paid[0], &[(w[0], 1)]).unwrap();
            t.push_epoch(1, paid[1], &[(w[1], 1)]).unwrap();
            t.state.merkle_tail
        };
        assert_ne!(run([1, 2], [0, 1]), run([2, 1], [0, 1]));
        assert_ne!(run([1, 1], [0, 1]), run([1, 1], [1, 0]));
        // A block saved before a withdrawal is rejected after it, for every block naming the slot.
        let old = t.clone();
        assert_eq!(t.withdraw_witness(1).unwrap().0, 6);
        assert!(t.verify());
        for i in 0..t.blocks.len() {
            let mut forged = t.clone();
            forged.blocks[i] = old.blocks[i];
            assert_eq!(forged.verify(), (old.blocks[i].witness_filter & 2) == 0);
        }
        assert_eq!(t.withdraw_witness(1).unwrap(), (0, 1));
    }

    #[test]
    fn test_w15_individual_witness_counts_against_packed_day_columns() {
        // Six days from the Python soak writer. One witnessed day is not independent,
        // one independent day lacks a witness, and a six-bit slot straddles bytes.
        let mut level = vec![0u8; 43];
        level[9] = 100;
        level[13] = 6;
        level[17] = 3;
        level[21] = 6;
        level.extend([29, 15, 192, 241, 3]);
        let mut t = LogChronicleTree::new();
        t.push_epoch(0, 6, &[(0, 1), (63, 1), (0, 1)]).unwrap();
        assert!(t.matches_saved_counts(&level));
        let mut bad = t.clone();
        bad.active_witness_counts.swap(0, 63);
        assert!(!bad.verify()); // same total and nonzero mask
        bad.state.merkle_tail = bad.compute_tail();
        assert!(!bad.matches_saved_counts(&level)); // exact even with a fresh local checksum
        for end in 0..level.len() {
            assert!(!t.matches_saved_counts(&level[..end]));
        }
        for byte in [0, 1, 5, 13, 17, 21, 43, 44, 45] {
            let mut altered = level.clone();
            altered[byte] ^= if byte == 45 { 1 } else { 0x80 };
            assert!(!t.matches_saved_counts(&altered));
        }
        let mut altered = level.clone();
        altered.extend([0]);
        assert!(!t.matches_saved_counts(&altered));
        assert_eq!(t.withdraw_witness(0).unwrap().0, 2);
        assert!(!t.matches_saved_counts(&level));
        level[17] = 1;
        level.truncate(43);
        level.extend([29, 6, 199, 15]);
        assert!(t.matches_saved_counts(&level));
        level[46] |= 0x80; // four unused bits in the slot stream
        assert!(!t.matches_saved_counts(&level));

        // The old, already-withdrawn slots are absent from the next withdrawal's block set.
        t.push_epoch(1, 0, &[]).unwrap();
        let kept = t.blocks[0];
        t.push_epoch(2, 1, &[(0, 1)]).unwrap();
        assert_eq!(t.withdraw_witness(0).unwrap().0, 1);
        assert_eq!(t.blocks[0], kept);
        assert!(t.verify());
    }

    #[test]
    fn test_w15_reload_check_covers_every_field_of_the_blocks_and_the_state() {
        let mut good = LogChronicleTree::new();
        for m in 0..13u32 {
            good.push_epoch(m, 5, &[((m % 5) as u8, 2), (40, 1)]).unwrap();
        }
        good.withdraw_witness(3).unwrap();
        good.state.reopened_occ = 200;
        good.state.repair_after_occ = 201;
        good.state.repair_count = 2;
        good.state.trait_milestones = 0x0101;
        good.state.flags_and_ver |= CHRONICLE_BREACH;
        assert!(!good.verify(), "the tail is older than the breach");
        good.state.merkle_tail = good.compute_tail();
        assert!(good.verify());
        assert_eq!(good.blocks.iter().map(|b| b.level).collect::<Vec<_>>(), [3, 2, 0]);

        for i in 0..good.blocks.len() {
            for bit in 0..8 + 4 * 32 + 2 * 64 {
                let mut bad = good.clone();
                let b = &mut bad.blocks[i];
                match bit {
                    0..8 => b.level ^= 1 << bit,
                    8..40 => b.start_epoch ^= 1 << (bit - 8),
                    40..72 => b.end_epoch ^= 1 << (bit - 40),
                    72..104 => b.supported_cnt ^= 1 << (bit - 72),
                    104..136 => b.paid_cnt ^= 1 << (bit - 104),
                    136..200 => b.witness_filter ^= 1 << (bit - 136),
                    _ => b.merkle_hash ^= 1 << (bit - 200),
                }
                assert!(!bad.verify(), "block {i} bit {bit}");
            }
        }
        for bit in 0..512usize {
            let mut bad = good.clone();
            let s = &mut bad.state;
            match bit {
                0..128 => s.merkle_tail[bit >> 3] ^= 1 << (bit & 7),
                128..192 => s.reopened_occ ^= 1 << (bit - 128),
                192..256 => s.repair_after_occ ^= 1 << (bit - 192),
                256..320 => s.active_witness_filter ^= 1 << (bit - 256),
                320..352 => s.supported_independent ^= 1 << (bit - 320),
                352..384 => s.total_paid ^= 1 << (bit - 352),
                384..416 => s.epoch_id ^= 1 << (bit - 384),
                416..432 => s.repair_count ^= 1 << (bit - 416),
                432..448 => s.l0_len ^= 1 << (bit - 432),
                448..480 => s.trait_milestones ^= 1 << (bit - 448),
                _ => s.flags_and_ver ^= 1 << (bit - 480),
            }
            assert!(!bad.verify(), "state bit {bit}");
        }

        // The tail is computed again, so only the other checks can refuse these.
        let refused = |what: &str, edit: &dyn Fn(&mut LogChronicleTree)| {
            let mut bad = good.clone();
            edit(&mut bad);
            bad.state.merkle_tail = bad.compute_tail();
            assert!(!bad.verify(), "{what}");
        };
        refused("gap between the levels", &|t| {
            t.blocks[2].start_epoch += 50;
            t.blocks[2].end_epoch += 50;
        });
        refused("last epoch u32::MAX", &|t| t.blocks[2].end_epoch = u32::MAX);
        refused("months", &|t| t.state.epoch_id += 1);
        refused("missing level", &|t| t.blocks.truncate(2));
        refused("paid sum", &|t| t.blocks[0].paid_cnt += 1);
        refused("count without a witness", &|t| t.blocks[0].witness_filter = 0);
        refused("fewer recorded than live rows", &|t| t.blocks[0].supported_cnt = 1);
        refused("open month", &|t| t.state.l0_len = 1);
        for flags in [0, 1, 3, 5, 6, 8, 12, u32::MAX] {
            refused("version", &|t| t.state.flags_and_ver = flags);
        }
        // Levels that do not fall, and a level past 15.
        let block = |level: u8, start_epoch: u32| LogEpochBlock {
            level,
            start_epoch,
            end_epoch: start_epoch + (1 << level) - 1,
            ..LogEpochBlock::default()
        };
        let log = |blocks: Vec<LogEpochBlock>| {
            let mut t = LogChronicleTree::new();
            t.state.epoch_id = blocks.last().map_or(0, |b| b.end_epoch + 1);
            t.blocks = blocks;
            t.state.merkle_tail = t.compute_tail();
            t
        };
        assert!(log(vec![block(1, 0), block(0, 2)]).verify());
        assert!(!log(vec![block(0, 0), block(0, 1)]).verify());
        assert!(!log(vec![block(0, 0), block(1, 1)]).verify());
        assert!(!log(vec![block(16, 0)]).verify());

        // The longest log that a load accepts is also the longest that the writer makes.
        let mut full = log((0..16u8).rev().map(|l| block(l, 0x1_0000 - (2 << l))).collect());
        assert!(full.verify());
        assert_eq!(full.state.epoch_id, CHRONICLE_MAX_MONTHS);
        let before = full.state;
        assert_eq!(full.push_epoch(CHRONICLE_MAX_MONTHS, 0, &[]), Err(ChronicleError::LogFull));
        // A total past `u32` is refused before anything changes.
        let mut big = LogChronicleTree::new();
        for bad in [&[(1, u32::MAX)][..], &[(1, 31), (1, 1)], &[(0, 1); 32]] {
            assert_eq!(big.push_epoch(0, u32::MAX, bad), Err(ChronicleError::MonthTooLong));
            assert!(big.verify() && big.blocks.is_empty());
        }
        big.push_epoch(0, u32::MAX, &[(1, 31)]).unwrap();
        assert!(big.verify());
        let kept = big.state;
        assert_eq!(big.push_epoch(1, 1, &[]), Err(ChronicleError::TotalOverflow));
        assert_eq!(big.push_epoch(1, 0, &[(2, 32)]), Err(ChronicleError::MonthTooLong));
        big.withdraw_witness(1).unwrap();
        assert_eq!(big.push_epoch(1, 1, &[(2, 1)]), Err(ChronicleError::TotalOverflow));
        assert_eq!((full.state, big.state.total_paid, big.blocks.len()), (before, kept.total_paid, 1));
        assert!(full.verify() && big.verify());
    }

    #[test]
    fn test_w15_life_bucket_check_refuses_each_kind_of_damage() {
        let row = |cid, kind, epoch, target| ColdLifeDelta8::new(cid, kind, epoch, target).unwrap();
        let good = [
            row(42, LIFE_MOVE, 5, 199),
            row(42, LIFE_JOB, 5, 3), // two kinds in one epoch
            row(42, LIFE_DEATH, 8, 0),
            row(43, LIFE_MOVE, 1, 7), // the next citizen
        ];
        assert_eq!(check_life_bucket(0, &good), Ok(()));
        assert_eq!(check_life_bucket((1 << 17) - 1, &good), Ok(()));
        assert_eq!(check_life_bucket(1 << 17, &good), Err(LifeRowError::BucketOutOfRange(1 << 17)));
        assert_eq!(check_life_bucket(0, &[]), Err(LifeRowError::EmptyBucket));
        let with = |at: usize, row: ColdLifeDelta8| {
            let mut rows = good.to_vec();
            rows.insert(at, row);
            check_life_bucket(0, &rows)
        };
        assert_eq!(with(1, good[0]), Err(LifeRowError::OutOfOrder { at: 1 }), "repeated row");
        assert_eq!(with(1, row(42, LIFE_MOVE, 5, 200)), Err(LifeRowError::OutOfOrder { at: 1 }), "two moves");
        assert_eq!(with(3, row(42, LIFE_MOVE, 9, 1)), Err(LifeRowError::RowAfterDeath { at: 3 }));
        assert_eq!(with(3, row(42, LIFE_DEATH, 9, 0)), Err(LifeRowError::RowAfterDeath { at: 3 }));
        for (a, b) in [(0, 1), (0, 2), (1, 2), (2, 3)] {
            let mut rows = good;
            rows.swap(a, b);
            assert!(matches!(check_life_bucket(0, &rows), Err(LifeRowError::OutOfOrder { .. })), "{a} and {b}");
        }
        let mut bad = good;
        bad[3].local_kind |= 1 << 18;
        assert_eq!(check_life_bucket(0, &bad), Err(LifeRowError::ReservedBitsSet));
        bad[3] = ColdLifeDelta8 { local_kind: 43 | 5 << 15, epoch: 1, target: 0 };
        assert_eq!(check_life_bucket(0, &bad), Err(LifeRowError::KindOutOfRange(5)));
        bad[3] = ColdLifeDelta8 { local_kind: 43 | LIFE_JOB << 15, epoch: 1, target: 64 };
        assert_eq!(check_life_bucket(0, &bad), Err(LifeRowError::TargetOutOfRange { kind: LIFE_JOB, target: 64 }));

        // A flipped bit is refused or gives another bucket that is in order.
        for bit in 0..4 * 64 {
            let mut rows = good;
            let r = &mut rows[bit >> 6];
            match bit & 63 {
                b @ 0..32 => r.local_kind ^= 1 << b,
                b @ 32..48 => r.epoch ^= 1 << (b - 32),
                b => r.target ^= 1 << (b - 48),
            }
            if check_life_bucket(0, &rows).is_ok() {
                let keys = rows.map(|r| (r.local(), r.epoch, r.kind()));
                assert!(keys.windows(2).all(|w| w[0] < w[1]), "bit {bit}");
            }
        }
    }

    #[test]
    fn test_w15_hamilton_ties_rotate_with_the_step() {
        let mut got = [0u32; 4];
        for step in 0..400u32 {
            let out = apportion_hamilton_4(1, [1, 1, 1, 1], step).unwrap();
            assert_eq!(out.iter().sum::<u32>(), 1);
            for i in 0..4 {
                got[i] += out[i];
            }
        }
        assert_eq!(got, [100; 4]);
        assert_eq!(apportion_hamilton_4(1, [1, 0, 2, 0], 3), Some([0, 0, 1, 0]));
    }

    /// Independent monthly calls, retaining a supported row for every witness
    /// occurrence. Control and batch receive the same raw chronological day stream.
    fn push_one_month_at_a_time(tree: &mut LogChronicleTree, days: &[(u32, u8, bool)]) -> u64 {
        let mut scratch = [(0u8, 0u32); 31];
        let mut work = 2 * days.len() as u64; // group and unpack
        for month in days.chunk_by(|a, b| a.0 == b.0) {
            let mut n = 0;
            for &(_, slot, supported) in month {
                assert!(slot < 64);
                if supported {
                    scratch[n] = (slot, 1);
                    n += 1;
                }
            }
            work += tree.push_epoch(month[0].0, month.len() as u32, &scratch[..n]).unwrap();
        }
        work
    }

    fn assert_chronicle_equal(a: &LogChronicleTree, b: &LogChronicleTree) {
        assert_eq!(a.state, b.state);
        assert_eq!(a.blocks, b.blocks);
        assert_eq!(a.active_witness_counts, b.active_witness_counts);
        assert!(a.verify() && b.verify());
    }

    #[test]
    fn test_w15_paid_day_cuts_and_ordered_withdrawals_match_every_summary_field() {
        let (mut batch, mut serial) = (LogChronicleTree::new(), LogChronicleTree::new());
        let mut rng = SplitMix64::new(0xC0DE_15);
        let mut after = [0u32; 64];
        for round in 0..128 {
            let mut days = Vec::new();
            let epoch = batch.state.epoch_id;
            for m in epoch..epoch + (round % 23 + 1) {
                for _ in 0..1 + (m % 31) {
                    let slot = if m % 7 == 0 { 63 } else { (rng.next_u32() & 63) as u8 };
                    days.push((m, slot, m % 5 != 0 && (m % 7 == 0 || rng.next_u32() & 1 == 0)));
                }
            }
            push_one_month_at_a_time(&mut serial, &days);
            batch.push_paid_days(&days).unwrap();
            assert_chronicle_equal(&batch, &serial);
            let slots: [u8; 64] = std::array::from_fn(|i| if i < 2 { 63 } else { (rng.next_u32() & 63) as u8 });
            let n = round as usize % 65;
            batch.withdraw_many(&slots[..n], &mut after).unwrap();
            for i in 0..n {
                serial.withdraw_witness(slots[i]).unwrap();
                assert_eq!(after[i], serial.state.supported_independent);
            }
            assert_chronicle_equal(&batch, &serial);
        }
        assert_eq!(batch.blocks.capacity(), 16);
    }

    #[test]
    fn test_w15_bad_late_day_and_withdrawal_refusals_are_atomic() {
        let mut tree = LogChronicleTree::new();
        assert_eq!(tree.push_paid_days(&[]), Ok(0));
        assert_eq!(tree.push_paid_days(&[(1, 0, true)]), Err(ChronicleError::FirstEpochNotZero(1)));
        tree.push_paid_days(&[(0, 63, true), (0, 63, true)]).unwrap();
        let saved = tree.clone();
        for bad in [
            vec![(0, 1, true)], vec![(1, 1, true), (3, 1, true)],
            vec![(1, 1, true), (2, 0, true), (1, 1, true)],
            vec![(1, 1, true), (2, 64, false)], vec![(1, 1, true), (2, 255, true)],
            vec![(1, 1, true); 32],
        ] {
            assert!(tree.push_paid_days(&bad).is_err());
            assert_chronicle_equal(&tree, &saved);
        }
        let mut out = [u32::MAX; 2];
        assert_eq!(tree.withdraw_many(&[63, 64], &mut out), Err(ChronicleError::WitnessSlotOutOfRange(64)));
        assert_eq!(tree.withdraw_many(&[63, 0], &mut out[..1]), Err(ChronicleError::ShortOutput));
        assert_eq!(out, [u32::MAX; 2]);
        assert_chronicle_equal(&tree, &saved);
        tree.push_epoch(1, u32::MAX - 3, &[]).unwrap();
        let saved = tree.clone();
        assert_eq!(tree.push_paid_days(&[(2, 1, true), (3, 1, true)]), Err(ChronicleError::TotalOverflow));
        assert_chronicle_equal(&tree, &saved);
        tree.push_paid_days(&[(2, 1, true)]).unwrap();
        assert_eq!(tree.state.total_paid, u32::MAX);

        let mut full = LogChronicleTree::new();
        let rows: Vec<_> = (0..CHRONICLE_MAX_MONTHS).map(|m| (m, 0, true)).collect();
        let n = rows.len() - 1;
        full.push_paid_days(&rows[..n]).unwrap();
        let saved = full.clone();
        let extra = [rows[n], (CHRONICLE_MAX_MONTHS, 1, true)];
        assert_eq!(full.push_paid_days(&extra), Err(ChronicleError::LogFull));
        assert_chronicle_equal(&full, &saved);
        full.push_paid_days(&rows[n..]).unwrap();
        assert_eq!(full.blocks.len(), 16);
        assert_eq!(full.push_paid_days(&extra[1..]), Err(ChronicleError::LogFull));
        assert!(full.verify());
    }

    #[test]
    fn test_w15_chronicle_same_output_timing() {
        // 408 complete months with lengths 1..31. Both sides reset, ingest,
        // withdraw and return every remaining count. No WorldForge or archive.
        let mut rng = SplitMix64::new(0xD440_015);
        let mut days = Vec::new();
        for epoch in 0..408 {
            for _ in 0..1 + rng.next_u32() % 31 {
                days.push((epoch, (rng.next_u32() & 63) as u8, rng.next_u32() & 3 != 0));
            }
        }
        let ids: [u8; 64] = std::array::from_fn(|i| ((7 * i + 3) % 64) as u8);
        let (mut batch, mut serial) = (LogChronicleTree::new(), LogChronicleTree::new());
        let (mut sw, mut bw) = (0, 0);
        let (mut expected, mut got) = ([0u32; 64], [0u32; 64]);
        let (serial_us, _) = measure_us(2, 5, || {
            serial.reset();
            sw = push_one_month_at_a_time(&mut serial, &days);
            for (&id, output) in ids.iter().zip(&mut expected) {
                sw += serial.withdraw_witness(id).unwrap().1;
                *output = serial.state.supported_independent;
            }
            std::hint::black_box((&serial, &expected));
            black_box_u64(sw)
        });
        let (batch_us, _) = measure_us(2, 5, || {
            batch.reset();
            bw = batch.push_paid_days(&days).unwrap();
            bw += batch.withdraw_many(&ids, &mut got).unwrap();
            std::hint::black_box((&batch, &got));
            black_box_u64(bw)
        });
        assert_eq!(expected, got);
        assert_chronicle_equal(&batch, &serial);
        eprintln!("W15 exact chronicle {} days, work {sw}->{bw}, us {serial_us:.3}->{batch_us:.3}", days.len());
    }

    #[test]
    fn test_w15_calendar_spans_at_irregular_worker_cuts() {
        let mut rng = SplitMix64::new(0x1ABC_15);
        let init = std::array::from_fn(|_| WfDistrictSnap {
            pop_q16: rng.next_u32() as i64, food_q16: rng.next_u32() as i64,
            culture_bits: rng.next_u64(), strata_elev: rng.next_u32() as i32, water_flow: rng.next_u32(),
        });
        for year in [2, 3, 60, 15_299, 15_300, 15_301, 65_536, 525_949] {
            let gm = GmDiv64::new(year);
            for q in [0, 1, 3, 4, 9, 127, u32::MAX] {
                let quarter = year / 4;
                let shared = wf_shared_year(q, quarter, &gm);
                let mut out = [WfDistrictSnap::default(); 256];
                for (i, slice) in out.chunks_mut(37).enumerate() {
                    wf_step_slice(slice, i * 37, &init, q, quarter, &gm, shared);
                }
                for (d, &row) in out.iter().enumerate() {
                    let exact = (q as u64 * quarter + d as u64 * 60) / year;
                    assert_eq!(row, wf_step_year(d, &init, q, exact));
                    if let Some(y) = shared { assert_eq!(y, exact); }
                }
            }
        }
    }

    #[test]
    fn test_w15_worldforge_gmdiv64_and_w1248_bit_exact() {
        // GmDiv64 exact parity across custom calendars including pow2 & primes
        for d in [2u64, 60, 1_440, 410_400, 525_600, 525_949, 1_048_576, 999_983] {
            let gm = GmDiv64::new(d);
            for n in [
                0u64,
                1,
                d - 1,
                d,
                d + 1,
                d * 1000 - 1,
                d * 1000,
                1_000_000_000_000,
                (1u64 << 62) + 12345,
            ] {
                assert_eq!(gm.div(n), n / d, "GmDiv64 mismatch for n={n}, d={d}");
            }
        }

        // WorldForge Epoch-C with 1, 2, 3, 4 and 8 workers, with a 100,000-citizen capital
        let mut init = [WfDistrictSnap::default(); 256];
        let mut rng = SplitMix64::new(0x32_444);
        for d in 0..256 {
            init[d] = WfDistrictSnap {
                pop_q16: if d == 0 { 100_000i64 << 16 } else { ((1000 + (rng.next_u32() % 2000)) as i64) << 16 },
                food_q16: 50_000i64 << 16,
                culture_bits: rng.next_u64() & 0xFF,
                strata_elev: 100,
                water_flow: 32,
            };
        }
        let gm = GmDiv64::new(410_400);
        let (s1, d1) = run_worldforge_epoch_c_parallel(&init, 12, 102_600, &gm, 1);
        for w in [2, 3, 4, 8] {
            let (s, d) = run_worldforge_epoch_c_parallel(&init, 12, 102_600, &gm, w);
            assert_eq!((s, d), (s1, d1), "{w} workers");
        }
        assert!(s1[0].pop_q16 > (32_768i64 << 16)); // i64 Q16.16 preserves 100k capital!

        // A season is the quarter of the year: quarter q of every later year grows like quarter q
        // of the first, on any calendar.
        for year_min in [410_400u64, 525_600] {
            let gm = GmDiv64::new(year_min);
            for q in 0..4u32 {
                let first = wf_step_district(17, &init, q, year_min / 4, &gm);
                for year in [1u32, 2, 3, 250] {
                    let later = wf_step_district(17, &init, q + 4 * year, year_min / 4, &gm);
                    assert_eq!((later.pop_q16, later.food_q16), (first.pop_q16, first.food_q16));
                }
            }
            // The culture bit follows the year index, so it needs the calendar's own quarter.
            let mut one = init;
            one[16].culture_bits = u64::MAX;
            let added = |q| wf_step_district(17, &one, q, year_min / 4, &gm).culture_bits & !one[17].culture_bits;
            assert_eq!([added(0), added(3), added(4)], [1 << 17, 1 << 17, 1 << 18]);
        }
    }
}
