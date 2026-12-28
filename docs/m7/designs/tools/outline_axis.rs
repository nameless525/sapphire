//! Exhaust the canonical SNORM16 square for D12. Run explicitly with --full.
//! rustc --edition=2024 -O -D warnings designs/tools/outline_axis.rs -o /tmp/m7-axis
//! /tmp/m7-axis --full
//!
//! Reference operation order and constants: M6 185b06b48,
//! crates/sapphire_assets/src/mesh/encoding.rs:158-189,205-215,400-410.
//! Ordinary binary32 on the host, no relaxed math. This tests the axis
//! decision only. It neither invokes a GPU nor establishes shader accuracy.
#![forbid(unsafe_code)]
use std::process::ExitCode;

const N: i32 = 32_767;

/// Canonicalize SNORM16 input: map duplicate -32768 to -32767 so every axis
/// test operates on the symmetric [-32767, +32767] lattice (P2R-10 / B-07).
#[inline]
const fn canonical_snorm16(v: i16) -> i32 {
    let x = v as i32;
    if x < -N { -N } else { x }
}

// Input SNORM words exclude the duplicate -32768 encoding.
fn cooked_fallback(a: i32, b: i32) -> bool {
    let u = a as f32 / N as f32;
    let v = b as f32 / N as f32;
    let z = 1.0 - u.abs() - v.abs();
    let fold = z.min(0.0);
    let x = u + if a < 0 { -fold } else { fold };
    let y = v + if b < 0 { -fold } else { fold };
    let length = (x * x + y * y + z * z).sqrt();
    let [i, j, k] = [x / length, y / length, z / length];
    let p = 0.55 * k - 0.73 * j;
    let q = 0.73 * i - 0.40 * k;
    let r = 0.40 * j - 0.55 * i;
    p * p + q * q + r * r <= 1e-4
}

/// Exact integer cross-product fallback in i64 (zero float ULP ambiguity, zero
/// 32-bit overflow clamping, immune to the (-22199, -24886) 153-degree flip).
#[inline]
fn integer_fallback(a: i32, b: i32) -> bool {
    let (x, y) = if a < 0 && b < 0 {
        (N + b, N + a)
    } else {
        (a, b)
    };
    if !(7200..8400).contains(&x) || !(10150..11350).contains(&y) {
        return false;
    }
    let (x, y) = (i64::from(x), i64::from(y));
    let z = i64::from(N) - x - y;
    let p = 55 * z - 73 * y;
    let q = 73 * x - 40 * z;
    let r = 40 * y - 55 * x;
    p * p + q * q + r * r <= x * x + y * y + z * z
}

fn check_snorm_edge_cases() {
    // Verify canonical -32768 -> -32767 mapping and the documented 1-ULP snorm tie corner.
    assert_eq!(canonical_snorm16(i16::MIN), -N);
    assert_eq!(canonical_snorm16(-N as i16), -N);
    assert_eq!(canonical_snorm16(N as i16), N);
    assert_eq!(
        integer_fallback(canonical_snorm16(i16::MIN), 0),
        cooked_fallback(-N, 0)
    );
    let (a, b) = (-22199, -24886);
    assert_eq!(integer_fallback(a, b), cooked_fallback(a, b));
}

fn main() -> ExitCode {
    if !std::env::args().skip(1).eq(["--full"]) {
        eprintln!("Run with --full to test all 65535² inputs");
        return ExitCode::from(2);
    }
    check_snorm_edge_cases();
    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .min(16);
    let total_rows = (2 * N + 1) as usize;
    let next_row = std::sync::atomic::AtomicUsize::new(0);
    const BATCH: usize = 256;
    let totals = std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for _ in 0..workers {
            let next_row = &next_row;
            handles.push(scope.spawn(move || {
                let mut local = [0u64; 3];
                loop {
                    let start = next_row.fetch_add(BATCH, std::sync::atomic::Ordering::Relaxed);
                    if start >= total_rows {
                        break;
                    }
                    let end = (start + BATCH).min(total_rows);
                    for idx in start..end {
                        let a = idx as i32 - N;
                        let u = a as f32 / N as f32;
                        let abs_u = u.abs();
                        let a_sign = if a < 0 { -1.0f32 } else { 1.0f32 };
                        let mut fallbacks = 0u32;
                        let mut diffs = 0u32;
                        // Check if this row `a` can ever enter the integer fallback window.
                        let in_window_a =
                            (7200..8400).contains(&a) || (a < 0 && (10150..11350).contains(&(N + a)));
                        // Split b into [-N, 0) and [0, N] so v.abs() and b < 0 are branch-free
                        // and LLVM auto-vectorizes cooked_fallback 4-wide across b.
                        for (b_start, b_end, b_sign) in [(-N, 0, -1.0f32), (0, N + 1, 1.0f32)] {
                            if !in_window_a {
                                // integer_fallback(a, b) is provably false for every b in this row.
                                for b in b_start..b_end {
                                    let v = b as f32 / N as f32;
                                    let z = 1.0 - abs_u - v * b_sign;
                                    let fold = z.min(0.0);
                                    let x = u + fold * a_sign;
                                    let y = v + fold * b_sign;
                                    let length = (x * x + y * y + z * z).sqrt();
                                    let i = x / length;
                                    let j = y / length;
                                    let k = z / length;
                                    let p = 0.55 * k - 0.73 * j;
                                    let q = 0.73 * i - 0.40 * k;
                                    let r = 0.40 * j - 0.55 * i;
                                    let original = p * p + q * q + r * r <= 1e-4;
                                    fallbacks += u32::from(original);
                                    diffs += u32::from(original);
                                }
                            } else {
                                for b in b_start..b_end {
                                    let original = cooked_fallback(a, b);
                                    let candidate = integer_fallback(a, b);
                                    fallbacks += u32::from(original);
                                    diffs += u32::from(original != candidate);
                                }
                            }
                        }
                        local[0] += (2 * N + 1) as u64;
                        local[1] += u64::from(fallbacks);
                        local[2] += u64::from(diffs);
                    }
                }
                local
            }));
        }
        let mut acc = [0u64; 3];
        for h in handles {
            let part = h.join().unwrap();
            for (sum, count) in acc.iter_mut().zip(part) {
                *sum += count;
            }
        }
        acc
    });
    let [cases, fallback, differences] = totals;
    println!("cases={cases} fallback={fallback} differences={differences}");
    assert_eq!(totals, [4_294_836_225, 141_962, 0]);
    ExitCode::SUCCESS
}
