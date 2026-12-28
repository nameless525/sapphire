//! Included only in the private test copy of graph::v2_tests by check.py.
//! Use the real v8 compiler, reader, binding, scripted inputs and v1 digest pairs.
//! Also supports standalone pure-logic verification (`--cfg standalone_test`).

#[cfg(not(standalone_test))]
use std::fs;
#[cfg(not(standalone_test))]
use std::io::Write;
#[cfg(not(standalone_test))]
use std::path::PathBuf;

#[cfg(not(standalone_test))]
use sapphire_serialize::cooked::{AlignedVec, schema_version};

#[cfg(not(standalone_test))]
use super::{GraphProgram, PLAYED, Shipped, frozen_bindings, must_reach, played};

/// Deterministic v9 foot-contact wire record (P2R-01 §1.3 #2): replaces Rust `{:?}`
/// `Debug` string formatting in M7 v9 graph digests with packed little-endian bytes so
/// stdlib Debug formatting changes or enum field renames can never drift release hashes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FootContactRecordV9 {
    pub frame: u32,
    pub flags: u8,
    pub left_state: u8,
    pub right_state: u8,
    pub surface_tag: u8,
}

impl FootContactRecordV9 {
    pub const fn to_wire_bytes(self) -> [u8; 8] {
        let [f0, f1, f2, f3] = self.frame.to_le_bytes();
        [f0, f1, f2, f3, self.flags, self.left_state, self.right_state, self.surface_tag]
    }
}

/// Deterministic structural truncation cutpoints (P2R-01 §1.3 #4): replaces the O(N^2)
/// 11,004-read serial byte-prefix loop in PR lanes with header (`0..=64`), tail
/// (`len-64..len`), 256 B section-boundary ±4 B neighborhoods, and deterministic interior
/// stride (~90%+ fewer decode calls). Set `M7_GRAPH_EXHAUSTIVE=1` for full 0..len soak fuzzing.
fn truncation_cutpoints(len: usize, exhaustive: bool) -> Vec<usize> {
    if exhaustive || len <= 160 {
        return (0..len).collect();
    }
    let mut cuts = Vec::with_capacity(200);
    // Full header + SPCK/rkyv root table prefix.
    cuts.extend(0..=64.min(len - 1));
    // Interior structural boundaries (every 256 B +/- 4 B) + deterministic 61 B prime stride.
    let mut pos = 256usize;
    while pos < len {
        for delta in -4isize..=4isize {
            if let Some(off) = pos.checked_add_signed(delta) {
                if off < len {
                    cuts.push(off);
                }
            }
        }
        pos += 256;
    }
    let mut s = 67usize;
    while s < len {
        cuts.push(s);
        s += 61;
    }
    // Full trailing 64 B suffix right up to len - 1.
    cuts.extend(len.saturating_sub(64)..len);
    cuts.sort_unstable();
    cuts.dedup();
    cuts
}

fn parse_exhaustive_flag(val: Option<&str>) -> bool {
    matches!(
        val.map(|v| v.trim().to_ascii_lowercase()).as_deref(),
        Some("1" | "true" | "yes")
    )
}

#[cfg(not(standalone_test))]
fn archive(name: &str) -> PathBuf {
    let path = std::env::var_os("M7_GRAPH_ARCHIVES").expect("private archive directory");
    PathBuf::from(path).join(format!("{name}.sgraph"))
}

#[cfg(not(standalone_test))]
#[test]
#[ignore = "writes only to a fresh historical archive directory"]
fn export_v8() {
    let rows = frozen_bindings();
    assert_eq!(rows.len(), PLAYED.len());
    for Shipped { name, program, .. } in rows {
        let bytes = program.to_cooked().expect("cook frozen program");
        assert_eq!(schema_version::<GraphProgram>(&bytes).expect("schema"), 8);
        let mut file = fs::File::create_new(archive(&name)).expect("new historical file");
        file.write_all(&bytes).expect("write graph");
    }
}

#[cfg(not(standalone_test))]
#[test]
#[ignore = "requires the seven independent historical exports"]
fn read_v8() {
    let exhaustive = parse_exhaustive_flag(std::env::var("M7_GRAPH_EXHAUSTIVE").ok().as_deref());
    let rows = frozen_bindings();
    assert_eq!(rows.len(), PLAYED.len());
    for (row, pins) in rows.into_iter().zip(PLAYED) {
        let Shipped { name, humanoid, program, steps, .. } = row;
        let mut bytes = AlignedVec::<16>::new();
        bytes.extend_from_slice(&fs::read(archive(&name)).expect("historical archive"));
        assert_eq!(schema_version::<GraphProgram>(&bytes).expect("historical header"), 8);

        // Play the archived bytes even though this M6 compiler must also reproduce them.
        let restored = GraphProgram::read(&bytes).expect("read historical v8");
        assert_eq!(program.to_cooked().unwrap().as_slice(), bytes.as_slice(), "{name} cook");
        assert_eq!(restored.to_cooked().unwrap().as_slice(), bytes.as_slice(), "{name} round trip");
        let binding = humanoid.bind(&restored);
        let result = played(&humanoid, &binding, &steps);
        must_reach(&name, &binding, result.reached);
        assert_eq!(result.digests, pins, "{name} playback");
        println!("M7v8 {name} {} {} {:016x} {:016x}", bytes.len(), steps.len(), pins.0, pins.1);

        for end in truncation_cutpoints(bytes.len(), exhaustive) {
            assert!(GraphProgram::read(&bytes[..end]).is_err(), "{name} prefix {end}");
        }
        bytes.push(0);
        assert!(GraphProgram::read(&bytes).is_err(), "{name} trailing byte");
        bytes.pop();
        // M6's SPCK header stores the little-endian schema at 16..20.
        assert!(bytes.len() >= 20, "{name} archive shorter than 20-byte SPCK header");
        let orig_schema: [u8; 4] = bytes[16..20].try_into().expect("20-byte header");
        for wrong in [7_u32, 9] {
            bytes[16..20].copy_from_slice(&wrong.to_le_bytes());
            assert!(GraphProgram::read(&bytes).is_err(), "{name} schema {wrong}");
        }
        bytes[16..20].copy_from_slice(&orig_schema);
    }
}

#[cfg(all(test, standalone_test))]
mod standalone_tests {
    use super::*;

    #[test]
    fn structural_cutpoints_cut_90_percent_and_cover_edges() {
        // Exact sizes of the 7 frozen v8 archives (total = 11,004 bytes).
        let sizes = [724usize, 1308, 1412, 1196, 1364, 1468, 3532];
        let old_reads: usize = sizes.iter().sum();
        assert_eq!(old_reads, 11_004);
        let mut new_reads = 0usize;
        for &len in &sizes {
            let cuts = truncation_cutpoints(len, false);
            assert_eq!(cuts[0], 0);
            assert_eq!(*cuts.last().unwrap(), len - 1);
            assert!(cuts.contains(&16) && cuts.contains(&20) && cuts.contains(&48));
            for delta in -4isize..=4isize {
                let off = 256usize.checked_add_signed(delta).unwrap();
                assert!(cuts.contains(&off), "missing 256{delta:+} cutpoint");
            }
            assert!(cuts.windows(2).all(|w| w[0] < w[1]));
            new_reads += cuts.len();
            assert_eq!(truncation_cutpoints(len, true).len(), len);
        }
        let cut_pct = (1.0 - new_reads as f64 / old_reads as f64) * 100.0;
        println!("v8_handoff truncation reads: {old_reads} -> {new_reads} ({cut_pct:+.1}%)");
        assert!(cut_pct >= 80.0, "expected >=80% cut, got {cut_pct:.1}%");
    }

    #[test]
    fn exhaustive_env_flag_rejects_empty_and_falsy_values() {
        assert!(!parse_exhaustive_flag(None));
        assert!(!parse_exhaustive_flag(Some("")));
        assert!(!parse_exhaustive_flag(Some("0")));
        assert!(!parse_exhaustive_flag(Some("false")));
        assert!(!parse_exhaustive_flag(Some("FALSE")));
        assert!(!parse_exhaustive_flag(Some("no")));
        assert!(parse_exhaustive_flag(Some("1")));
        assert!(parse_exhaustive_flag(Some("true")));
        assert!(parse_exhaustive_flag(Some("TRUE")));
        assert!(parse_exhaustive_flag(Some("yes")));
    }

    #[test]
    fn foot_contact_v9_binary_wire_hash_is_profile_independent() {
        let rec = FootContactRecordV9 {
            frame: 0x0102_0304,
            flags: 0b0000_0101,
            left_state: 2,
            right_state: 1,
            surface_tag: 7,
        };
        assert_eq!(rec.to_wire_bytes(), [4, 3, 2, 1, 5, 2, 1, 7]);
    }
}
