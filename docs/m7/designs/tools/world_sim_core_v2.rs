#![forbid(unsafe_code)]
//! Sapphire M7 — WorldSimCore v2 18-Kernel SOTA Safe-Rust Benchmark, ABI & Determinism Suite.
//!
//! Standalone zero-external-crate Rust (`std` only, `#![forbid(unsafe_code)]`).
//! Compiles offline in one invocation with:
//!   rustc --edition=2021 -O -C overflow-checks=yes -C llvm-args=-fp-contract=off -D warnings designs/tools/world_sim_core_v2.rs
//! (adding `-C target-feature=-fma` on x86_64).
//!
//! Implements all 18 bit-deterministic living-world kernels (`W1`..`W18`) across 4 submodules:
//!   world_sim_v2/cognition_social.rs        W1..W4   (D21, D23, D24/D25, D31)
//!   world_sim_v2/worldscale_fields_econ.rs  W5..W9   (D24, D25, D26, D27, D28)
//!   world_sim_v2/polities_society_camp.rs   W10..W15 (D29, D30, D31, D32, D33, D34, D44)
//!   world_sim_v2/seams_sandbox_parallel.rs  W16..W18 (D14/D18/D22/D36/D37/D38, D32/D35, D24/D25)
//!
//! CLI flags:
//!   --text (default)     Human-readable scorecard table
//!   --json               Machine-readable JSON report
//!   --kernel <W1..W18>   Run a single kernel by ID or name (alias: --gate <W1..W18>)

#[path = "world_sim_v2/cognition_social.rs"]
pub mod cognition_social;
#[path = "world_sim_v2/polities_society_camp.rs"]
pub mod polities_society_camp;
#[path = "world_sim_v2/seams_sandbox_parallel.rs"]
pub mod seams_sandbox_parallel;
#[path = "world_sim_v2/worldscale_fields_econ.rs"]
pub mod worldscale_fields_econ;

use std::env;
use std::process;
use std::time::Instant;

// ---------------------------------------------------------------------------
// Shared Benchmark Report & Deterministic Helpers (Contract for W1..W18)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct KernelReport {
    pub id: &'static str,
    pub name: &'static str,
    pub subsystem: &'static str,
    pub baseline_us: f64,
    pub v2_us: f64,
    pub cpu_reduction_pct: f64,
    pub baseline_work: u64,
    pub v2_work: u64,
    pub work_reduction_pct: f64,
    pub baseline_bytes: u64,
    pub v2_bytes: u64,
    pub mem_reduction_pct: f64,
    pub digest: u64,
    pub invariant_ok: bool,
    pub notes: String,
}

#[derive(Clone, Copy, Debug)]
pub struct SplitMix64(pub u64);

impl SplitMix64 {
    #[inline]
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    #[inline]
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    #[inline]
    pub fn next_u32(&mut self) -> u32 {
        (self.next_u64() >> 32) as u32
    }
}

#[inline]
pub fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

#[inline]
pub fn mix_u64(mut acc: u64, v: u64) -> u64 {
    acc ^= v
        .wrapping_add(0x9E37_79B9_7F4A_7C15)
        .wrapping_add(acc << 6)
        .wrapping_add(acc >> 2);
    acc = (acc ^ (acc >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    acc = (acc ^ (acc >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    acc ^ (acc >> 31)
}

#[inline(never)]
pub fn black_box_u64(x: u64) -> u64 {
    std::hint::black_box(x)
}

/// Runs `warmup` warmup calls followed by 5 timing rounds (each executing `iters` calls)
/// and returns `(median_us_per_iter, return_value)`. Every call, warmup included, must return the same
/// digest. The digests of a round are compared after its clock has stopped.
/// A kernel times all rounds of its baseline and then all rounds of v2. The arms are not interleaved,
/// and nothing is timed again to reach a figure.
pub fn measure_us<F: FnMut() -> u64>(warmup: usize, iters: usize, mut f: F) -> (f64, u64) {
    let iters = if iters == 0 { 1 } else { iters };
    let mut seen = None;
    for _ in 0..warmup {
        same_call_digest(&mut seen, black_box_u64(f()));
    }
    let mut got = vec![0u64; iters];
    let mut rounds = [0.0f64; 5];
    for slot in &mut rounds {
        let t0 = Instant::now();
        for digest in &mut got {
            *digest = black_box_u64(f());
        }
        let elapsed_ns = t0.elapsed().as_nanos() as f64;
        *slot = (elapsed_ns / (iters as f64)) * 1e-3;
        for &digest in &got {
            same_call_digest(&mut seen, digest);
        }
    }
    rounds.sort_by(|a, b| a.total_cmp(b));
    let med = rounds[2];
    let clamped = if med < 1e-4 { 1e-4 } else { med };
    (clamped, got[0])
}

#[inline]
pub fn reduction_pct(base: f64, opt: f64) -> f64 {
    if base <= 0.0 {
        0.0
    } else {
        ((base - opt) / base) * 100.0
    }
}

// ---------------------------------------------------------------------------
// Orchestration, Pass Criteria & Serialization
// ---------------------------------------------------------------------------

/// Owner target for the CPU, work and memory cuts. It sets the label and nothing else.
pub const SAVINGS_TARGET_PCT: f64 = 70.0;

/// What each kernel is compared with. "m6: <what>" is an M6 code path and "standard: <name>" is a fair
/// standard algorithm that bills the same things. "uncached" repeats work that an engine keeps, and
/// "synthetic" is any other comparison: the two arms do different work or count by different rules.
/// No saving against the last two may be published.
pub const BASELINES: [(&str, &str); 18] = [
    ("W1", "synthetic"), // f32 curves, scalar CG6, tuple sort and hash-map planner
    ("W2", "synthetic"), // rule scans, sorted overlay, flat 32-float recall
    ("W3", "synthetic"), // per-proof fold and rumor spread omit admission and final projection
    ("W4", "standard: 40 B row scan, one closed-form jump per kernel"),
    ("W5", "standard: binary-heap router, direct fold, word-scan SIEVE"),
    ("W6", "standard: full snapshot replay and full hash"),
    ("W7", "standard: dense active planes and bricks, one flux per face"),
    ("W8", "standard: sorted uniform-price sweep, pro-rata fills, sparse BOM"),
    ("W9", "standard: dense census, scan migration, dense surface nets"),
    ("W10", "standard: direct district fold"),
    ("W11", "standard: binary heap timers"),
    ("W12", "standard: per-target edge index"),
    ("W13", "standard: 5 x 5 stamps, full rebuild"),
    ("W14", "standard: sorted rules, dense diffusion, scalar EMA and four-guild census"),
    ("W15", "synthetic"), // witness counters omit archive and reload checks
    ("W16", "standard: one bit grid, full Dijkstra, sorted quests, flag scan, full DNA rows, room-row memo"),
    ("W17", "standard: full 320 KiB arena reset"),
    ("W18", "standard: AoS in natural order, serial full-key sort"),
];

/// Expected digest of each kernel. Both tables are filled once, in the pin step after every lane has
/// merged. An empty table is not checked; a filled one must hold every kernel.
pub const PINNED_DIGEST: &[(&str, u64)] = &[
    ("W1", 0xec6c419f5e91f69d),
    ("W2", 0xfe9bf357117b8ad9),
    ("W3", 0x3e031b1780ad203b),
    ("W4", 0xa386d31a8ab5b6fa),
    ("W5", 0xc833162039eba219),
    ("W6", 0x7356f1d93f2e74d3),
    ("W7", 0xffbbc4a7c520cae4),
    ("W8", 0xcfd94d402a172db3),
    ("W9", 0x5bdefef6a43327fb),
    ("W10", 0x3d08e4ab2fb83584),
    ("W11", 0xa0213d34c713deed),
    ("W12", 0xe67d24ac73c98921),
    ("W13", 0x1810421cdc2e5695),
    ("W14", 0xbb03382b8e3523f6),
    ("W15", 0x5121f63f32874f5d),
    ("W16", 0x2193452dd647bd9b),
    ("W17", 0xdcd8261bf83c254f),
    ("W18", 0xbb7e4577d80aa410),
];
/// Expected `[baseline_work, v2_work, baseline_bytes, v2_bytes]` of each kernel.
pub const PINNED_COUNTS: &[(&str, [u64; 4])] = &[
    ("W1", [253955, 56102, 58192, 65784]),
    ("W2", [289084, 19134, 894976, 276928]),
    ("W3", [254016, 4609, 1114112, 1193920]),
    ("W4", [412288, 3363, 1024838, 447038]),
    ("W5", [34972, 33285, 239920, 153072]),
    ("W6", [239585, 82667, 120688, 107774]),
    ("W7", [124032, 37880, 108944, 54746]),
    ("W8", [42877, 14609, 384, 646]),
    ("W9", [345472, 58976, 119680, 35392]),
    ("W10", [31336, 1632, 22176, 1744]),
    ("W11", [13284, 5005, 47104, 26888]),
    ("W12", [83369, 6991, 12676, 12488]),
    ("W13", [260930, 10470, 11008, 11008]),
    ("W14", [332999, 14069, 36338, 6390]),
    ("W15", [27072, 31701, 260, 1136]),
    ("W16", [10662, 5638, 29312, 16848]),
    ("W17", [40400, 169, 327680, 328336]),
    ("W18", [137214, 38910, 8651008, 5393152]),
];

pub fn baseline(id: &str) -> &'static str {
    BASELINES.iter().find(|b| b.0 == id).expect("every kernel names its baseline").1
}

/// `cuts` holds the CPU, work and memory cuts that exist for the kernel.
pub fn savings_label(baseline: &str, cuts: &[f64]) -> &'static str {
    if !baseline.starts_with("m6: ") && !baseline.starts_with("standard: ") {
        "no fair baseline"
    } else if cuts.iter().all(|cut| *cut >= SAVINGS_TARGET_PCT) {
        "meets target"
    } else {
        "below target"
    }
}

fn pin_ok<T: PartialEq>(pins: &[(&str, T)], id: &str, got: T) -> bool {
    pins.is_empty() || pins.iter().any(|(pinned_id, want)| *pinned_id == id && *want == got)
}

pub fn kernel_label(r: &KernelReport) -> &'static str {
    savings_label(baseline(r.id), &[r.cpu_reduction_pct, r.work_reduction_pct, r.mem_reduction_pct])
}

fn correct_against(r: &KernelReport, digests: &[(&str, u64)], counts: &[(&str, [u64; 4])]) -> bool {
    r.invariant_ok
        && pin_ok(digests, r.id, r.digest)
        && pin_ok(counts, r.id, [r.baseline_work, r.v2_work, r.baseline_bytes, r.v2_bytes])
}

/// Correctness only: the invariants hold and the digest and the counts equal their pins. The other
/// term, one digest in every call of an arm, is asserted by `same_call_digest` in `measure_us`.
pub fn correct_ok(r: &KernelReport) -> bool {
    correct_against(r, PINNED_DIGEST, PINNED_COUNTS)
}

/// One timed arm must return the same digest in every call.
fn same_call_digest(seen: &mut Option<u64>, got: u64) {
    let first = *seen.get_or_insert(got);
    assert!(first == got, "a call returned digest 0x{got:016x}, the first call 0x{first:016x}");
}

/// A failed assert is a correctness failure, so the process ends with 1 and not with Rust's 101.
fn exit_1_on_panic() {
    std::panic::set_hook(Box::new(|info| {
        eprintln!("correctness failure: {info}");
        std::process::exit(1);
    }));
}

pub fn compute_combined_digest(reports: &[KernelReport]) -> u64 {
    let mut acc: u64 = 0x5A99_410E_0007_0002;
    for r in reports {
        acc = mix_u64(acc, fnv1a64(r.id.as_bytes()));
        acc = mix_u64(acc, fnv1a64(r.name.as_bytes()));
        acc = mix_u64(acc, r.digest);
        acc = mix_u64(acc, u64::from(r.invariant_ok));
    }
    acc
}

/// Kernel IDs and names in report order.
pub const KERNELS: [(&str, &str); 18] = [
    ("W1", "cog_iaus_policy_goap_v2"),
    ("W2", "social_cif_sfdb_memory_v2"),
    ("W3", "gossip_icdp_si_v2"),
    ("W4", "governor_catchup_wheel_v2"),
    ("W5", "worldscale_rmap_radix_sieve_v2"),
    ("W6", "rollback_delta_taint_v2"),
    ("W7", "fields_pyra_flux_v2"),
    ("W8", "econ_cda_leontief_iceberg_v2"),
    ("W9", "biosphere_lefkovitch_sdf_v2"),
    ("W10", "deontic_pred_veto_v2"),
    ("W11", "calendar_hhtw_sessions_v2"),
    ("W12", "diplomacy_coalition_kuran_v2"),
    ("W13", "settlement_zoning_labor_v2"),
    ("W14", "mastery_presence_cycles_v2"),
    ("W15", "chronicle_campaign_worldforge_v2"),
    ("W16", "worldsim_seams_unifier_v2"),
    ("W17", "dualvm_sandbox_cfg_verify_v2"),
    ("W18", "morton_parallel_lockstep_v2"),
];

/// Index into `KERNELS` of an ID or a name, any letter case.
pub fn find_kernel(want: &str) -> Option<usize> {
    KERNELS.iter().position(|(id, name)| id.eq_ignore_ascii_case(want) || name.eq_ignore_ascii_case(want))
}

fn run_kernel(index: usize) -> KernelReport {
    match index + 1 {
        1 => cognition_social::bench_w1(),
        2 => cognition_social::bench_w2(),
        3 => cognition_social::bench_w3(),
        4 => cognition_social::bench_w4(),
        5 => worldscale_fields_econ::run_w5_worldscale_rmap_radix_sieve(),
        6 => worldscale_fields_econ::run_w6_rollback_delta_taint(),
        7 => worldscale_fields_econ::run_w7_fields_pyra_flux(),
        8 => worldscale_fields_econ::run_w8_econ_cda_leontief_iceberg(),
        9 => worldscale_fields_econ::run_w9_biosphere_lefkovitch_sdf(),
        10 => polities_society_camp::bench_w10_deontic_pred_veto(),
        11 => polities_society_camp::bench_w11_calendar_hhtw_sessions(),
        12 => polities_society_camp::bench_w12_diplomacy_coalition_kuran(),
        13 => polities_society_camp::bench_w13_settlement_zoning_labor(),
        14 => polities_society_camp::bench_w14_mastery_presence_cycles(),
        15 => polities_society_camp::bench_w15_chronicle_worldforge(),
        16 => seams_sandbox_parallel::bench_w16_seams(),
        17 => seams_sandbox_parallel::bench_w17_sandbox_verifier(),
        _ => seams_sandbox_parallel::bench_w18_parallel_lockstep(),
    }
}

pub fn run_all_kernels() -> (Vec<KernelReport>, u64) {
    let mut reports = Vec::with_capacity(18);
    reports.extend(cognition_social::run_all());
    reports.extend(worldscale_fields_econ::run_all());
    reports.extend(polities_society_camp::run_all());
    reports.extend(seams_sandbox_parallel::run_all());
    let digest = compute_combined_digest(&reports);
    (reports, digest)
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                use std::fmt::Write;
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

fn format_json_f64(v: f64) -> String {
    if v.is_finite() {
        format!("{v:.4}")
    } else {
        "0.0".to_string()
    }
}

fn print_json(reports: &[KernelReport], combined_digest: u64, all_passed: bool) {
    println!("{{");
    println!("  \"suite\": \"world_sim_core_v2\",");
    println!("  \"schema_version\": 1,");
    println!("  \"all_passed\": {},", if all_passed { "true" } else { "false" });
    println!("  \"overall_state_digest\": \"0x{combined_digest:016x}\",");
    println!("  \"state_digest\": \"0x{combined_digest:016x}\",");
    println!("  \"kernel_count\": {},", reports.len());
    println!("  \"savings_target_pct\": {SAVINGS_TARGET_PCT:.1},");
    println!("  \"kernels\": [");
    for (idx, r) in reports.iter().enumerate() {
        let passed = correct_ok(r);
        let comma = if idx + 1 < reports.len() { "," } else { "" };
        println!("    {{");
        println!("      \"id\": \"{}\",", json_escape(r.id));
        println!("      \"name\": \"{}\",", json_escape(r.name));
        println!("      \"subsystem\": \"{}\",", json_escape(r.subsystem));
        println!("      \"passed\": {},", if passed { "true" } else { "false" });
        println!("      \"invariant_ok\": {},", if r.invariant_ok { "true" } else { "false" });
        println!("      \"baseline_us\": {},", format_json_f64(r.baseline_us));
        println!("      \"v2_us\": {},", format_json_f64(r.v2_us));
        println!("      \"cpu_reduction_pct\": {},", format_json_f64(r.cpu_reduction_pct));
        println!("      \"baseline_work\": {},", r.baseline_work);
        println!("      \"v2_work\": {},", r.v2_work);
        println!("      \"work_reduction_pct\": {},", format_json_f64(r.work_reduction_pct));
        println!("      \"baseline_bytes\": {},", r.baseline_bytes);
        println!("      \"v2_bytes\": {},", r.v2_bytes);
        println!("      \"mem_reduction_pct\": {},", format_json_f64(r.mem_reduction_pct));
        println!("      \"baseline\": \"{}\",", json_escape(baseline(r.id)));
        println!("      \"savings\": \"{}\",", kernel_label(r));
        println!("      \"digest\": \"0x{:016x}\",", r.digest);
        println!("      \"notes\": \"{}\"", json_escape(&r.notes));
        println!("    }}{comma}");
    }
    println!("  ]");
    println!("}}");
}

fn short_subsys(s: &str) -> &str {
    let token = s.split_whitespace().next().unwrap_or(s);
    if token.len() <= 16 {
        token
    } else {
        &token[..16]
    }
}

fn print_table(reports: &[KernelReport], combined_digest: u64, all_passed: bool) {
    println!("Sapphire M7 WorldSimCore v2 — 18-Kernel Safe-Rust Benchmark & Determinism Suite");
    println!(
        "{:<4} {:<33} {:<16} {:>9} {:>9} {:>7} {:>7} {:>7} {:>4} {:>18}  {}",
        "ID", "Kernel", "Subsys", "Base us", "v2 us", "CPU%", "Work%", "Mem%", "Inv", "Digest", "Savings (baseline)"
    );
    println!("{}", "-".repeat(125));
    let mut pass_cnt = 0usize;
    for r in reports {
        let ok = correct_ok(r);
        if ok {
            pass_cnt += 1;
        }
        println!(
            "{:<4} {:<33} {:<16} {:>9.2} {:>9.2} {:>6.2}% {:>6.2}% {:>6.2}% {:>4} 0x{:016x}  {} ({})",
            r.id,
            r.name,
            short_subsys(r.subsystem),
            r.baseline_us,
            r.v2_us,
            r.cpu_reduction_pct,
            r.work_reduction_pct,
            r.mem_reduction_pct,
            if r.invariant_ok { "OK" } else { "FAIL" },
            r.digest,
            kernel_label(r),
            baseline(r.id),
        );
    }
    println!("{}", "-".repeat(125));
    println!(
        "Summary: {}/{} kernels correct | overall_state_digest=0x{:016x} | status={}",
        pass_cnt,
        reports.len(),
        combined_digest,
        if all_passed { "PASS" } else { "FAIL" }
    );
}

fn main() {
    exit_1_on_panic();
    let args: Vec<String> = env::args().skip(1).collect();
    let mut json_mode = false;
    let mut filter_kernel: Option<String> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => json_mode = true,
            "--text" => json_mode = false,
            "--kernel" | "--gate" => {
                if i + 1 >= args.len() {
                    eprintln!("error: {} requires a kernel ID (e.g. W1..W18)", args[i]);
                    process::exit(2);
                }
                i += 1;
                filter_kernel = Some(args[i].clone());
            }
            other => {
                eprintln!("unknown argument: {other}");
                process::exit(2);
            }
        }
        i += 1;
    }

    let (reports, combined_digest) = match &filter_kernel {
        None => run_all_kernels(),
        Some(want) => {
            let Some(index) = find_kernel(want) else {
                eprintln!("error: unknown kernel '{want}'");
                process::exit(2);
            };
            let reports = vec![run_kernel(index)];
            let digest = compute_combined_digest(&reports);
            (reports, digest)
        }
    };

    let expected_count_ok = filter_kernel.is_some() || reports.len() == 18;
    let all_passed = expected_count_ok && reports.iter().all(correct_ok);

    if json_mode {
        print_json(&reports, combined_digest, all_passed);
    } else {
        print_table(&reports, combined_digest, all_passed);
    }

    if !all_passed {
        process::exit(1);
    }
}

#[cfg(test)]
mod root_tests {
    use super::*;

    #[test]
    fn root_splitmix64_determinism_and_nonzero_spread() {
        let mut a = SplitMix64::new(0x5A99_410E_0007_0001);
        let mut b = SplitMix64::new(0x5A99_410E_0007_0001);
        let mut seen = [0u64; 16];
        for i in 0..16 {
            let va = a.next_u64();
            let vb = b.next_u64();
            assert_eq!(va, vb);
            seen[i] = va;
        }
        for i in 0..16 {
            for j in (i + 1)..16 {
                assert_ne!(seen[i], seen[j]);
            }
        }
        let mut c = SplitMix64::new(42);
        let mut d = SplitMix64::new(42);
        assert_eq!(c.next_u32(), (d.next_u64() >> 32) as u32);
    }

    #[test]
    fn root_fnv1a64_and_mix_u64_vectors() {
        assert_eq!(fnv1a64(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a64(b"foobar"), 0x8594_4171_f739_67e8);
        let m1 = mix_u64(0x1234_5678, 1);
        let m2 = mix_u64(0x1234_5678, 2);
        assert_ne!(m1, m2);
        assert_eq!(mix_u64(0x1234_5678, 1), m1);
    }

    #[test]
    fn root_reduction_pct_and_json_escape() {
        assert_eq!(reduction_pct(0.0, 10.0), 0.0);
        assert_eq!(reduction_pct(100.0, 25.0), 75.0);
        assert_eq!(json_escape("a\"b\\c\nd"), "a\\\"b\\\\c\\nd");
    }

    #[test]
    fn root_savings_only_set_the_label() {
        for fair in ["m6: x", "standard: x"] {
            assert_eq!(savings_label(fair, &[70.0, 70.0, 70.0]), "meets target");
            for cuts in [[69.9, 99.0, 99.0], [99.0, 69.9, 99.0], [99.0, 99.0, 69.9]] {
                assert_eq!(savings_label(fair, &cuts), "below target");
            }
            assert_eq!(savings_label(fair, &[99.0]), "meets target"); // a cut that does not exist is left out
        }
        for unfair in ["synthetic", "uncached"] {
            assert_eq!(savings_label(unfair, &[99.0, 99.0, 99.0]), "no fair baseline");
        }
    }

    #[test]
    fn root_correct_ok_reads_the_invariant_and_the_pins_only() {
        let mut r = KernelReport {
            id: "W1",
            name: "x",
            subsystem: "x",
            baseline_us: 2.0,
            v2_us: 1.9,
            cpu_reduction_pct: 5.0,
            baseline_work: 10,
            v2_work: 9,
            work_reduction_pct: 10.0,
            baseline_bytes: 8,
            v2_bytes: 7,
            mem_reduction_pct: 12.5,
            digest: 0xD1,
            invariant_ok: true,
            notes: String::new(),
        };
        let (digests, counts) = ([("W1", 0xD1)], [("W1", [10, 9, 8, 7])]);
        assert!(correct_against(&r, &[], &[]) && correct_against(&r, &digests, &counts));
        (r.cpu_reduction_pct, r.work_reduction_pct, r.mem_reduction_pct) = (99.0, 99.0, 99.0);
        assert!(correct_against(&r, &digests, &counts));
        assert!(!correct_against(&r, &[("W1", 0xD2)], &counts), "wrong digest");
        for i in 0..4 {
            let mut wrong = counts;
            wrong[0].1[i] += 1;
            assert!(!correct_against(&r, &digests, &wrong), "wrong count {i}");
        }
        assert!(!correct_against(&r, &[("W2", 0xD1)], &counts), "kernel without a pin");
        r.invariant_ok = false;
        assert!(!correct_against(&r, &digests, &counts));
    }

    #[test]
    fn root_every_kernel_names_its_baseline() {
        for (i, (id, name)) in BASELINES.iter().enumerate() {
            assert_eq!(*id, format!("W{}", i + 1));
            let what = name.strip_prefix("m6: ").or_else(|| name.strip_prefix("standard: "));
            assert!(what.is_some_and(|w| !w.is_empty()) || matches!(*name, "uncached" | "synthetic"), "{id} {name}");
        }
    }

    #[test]
    #[should_panic(expected = "a call returned digest")]
    fn root_a_round_with_another_digest_fails() {
        let mut calls = 0u64;
        measure_us(0, 1, || {
            calls += 1;
            calls
        });
    }

    /// The last call of every round returns the same value here. Only the calls inside a round differ.
    #[test]
    #[should_panic(expected = "a call returned digest")]
    fn root_a_call_inside_a_round_with_another_digest_fails() {
        let mut calls = 0u64;
        measure_us(0, 4, || {
            calls += 1;
            calls % 4
        });
    }

    /// Only the first call differs, and it is a warmup call.
    #[test]
    #[should_panic(expected = "a call returned digest")]
    fn root_a_warmup_call_with_another_digest_fails() {
        let mut calls = 0u64;
        measure_us(1, 1, || {
            calls += 1;
            u64::from(calls == 1)
        });
    }

    #[test]
    fn root_measure_us_makes_every_call_and_returns_the_digest() {
        let mut calls = 0u64;
        let (us, digest) = measure_us(3, 4, || {
            calls += 1;
            0xD16
        });
        assert!(us > 0.0);
        assert_eq!((digest, calls), (0xD16, 3 + 5 * 4));
    }

    #[test]
    fn root_kernel_filter_finds_ids_and_names_and_runs_the_right_one() {
        for (i, (id, name)) in KERNELS.iter().enumerate() {
            assert_eq!((find_kernel(id), find_kernel(&id.to_lowercase()), find_kernel(name)), (Some(i), Some(i), Some(i)));
        }
        assert_eq!((find_kernel("W0"), find_kernel("W19"), find_kernel("")), (None, None, None));
        for (i, kernel) in KERNELS.iter().enumerate() {
            let r = run_kernel(i);
            assert_eq!((r.id, r.name), *kernel);
        }
    }

    #[test]
    fn root_all_18_kernels_correct_and_bit_deterministic() {
        let (r1, dig1) = run_all_kernels();
        let (r2, dig2) = run_all_kernels();
        assert_eq!(r1.len(), 18, "expected 18 kernels W1..W18, got {}", r1.len());
        assert_eq!(r2.len(), 18);
        assert_eq!(dig1, dig2, "combined digest mismatch across repeated runs");

        for (idx, (a, b)) in r1.iter().zip(r2.iter()).enumerate() {
            let expected_id = format!("W{}", idx + 1);
            assert_eq!(a.id, expected_id, "kernel order mismatch at index {idx}");
            assert_eq!((a.id, a.name), KERNELS[idx]);
            assert_eq!(a.digest, b.digest, "{} non-deterministic digest", a.id);
            assert!(correct_ok(a), "{} is not correct ({})", a.id, a.notes);
            assert_eq!(
                [a.baseline_work, a.v2_work, a.baseline_bytes, a.v2_bytes],
                [b.baseline_work, b.v2_work, b.baseline_bytes, b.v2_bytes],
                "{} counts changed between two runs",
                a.id
            );
        }
    }
}
