//! Scratch G1 terminal-command oracle for one pinned M6 tree.
//!
//! From a pinned checkout with a populated offline Cargo cache, set PROBE to
//! this file's absolute path and use a fresh, separate directory per revision.
//!
//!     export CARGO_TARGET_DIR="$(mktemp -d)"
//!     cargo +1.99.0 build --frozen --lib -p sapphire_gameplay -p sapphire_core
//!     d="$CARGO_TARGET_DIR/debug"
//!     rustc +1.99.0 --edition 2024 -L dependency="$d/deps" \
//!       --extern sapphire_gameplay="$d/libsapphire_gameplay.rlib" \
//!       --extern sapphire_core="$d/libsapphire_core.rlib" "$PROBE" -o "$d/g1-terminal"
//!     "$d/g1-terminal"
//!
//! Fixtures stay in memory. No replay files or archive checksums are updated.
//! Compare output on like architectures. The checks verify the full parity tuple
//! `(trail, final_checksum, tables_hash, timing_assist, decoded_commands)` so
//! terminal commands cannot hide behind trail-only comparisons.

#![cfg_attr(standalone_g1_test, allow(dead_code))]

#[cfg(not(standalone_g1_test))]
use sapphire_core::Name;
#[cfg(not(standalone_g1_test))]
use sapphire_gameplay::{ZoneStart, assist::TimingAssist, replay::*};

const REPLAY_MAGIC: &[u8; 8] = b"SREPLAY\0";
const MIN_REPLAY_BYTES: usize = 24;

/// Validate magic header and minimum length before slicing version, layout, and trailer hash.
fn parse_header_and_trailer(bytes: &[u8]) -> (u32, u32, u64) {
    assert!(
        bytes.len() >= MIN_REPLAY_BYTES,
        "encoded replay shorter than minimum header+trailer ({} < {MIN_REPLAY_BYTES})",
        bytes.len()
    );
    assert_eq!(
        &bytes[..8],
        REPLAY_MAGIC,
        "encoded replay missing SREPLAY\\0 magic header"
    );
    let version = u32::from_le_bytes(bytes[8..12].try_into().unwrap());
    let layout = u32::from_le_bytes(bytes[12..16].try_into().unwrap());
    let file_hash = u64::from_le_bytes(bytes[bytes.len() - 8..].try_into().unwrap());
    (version, layout, file_hash)
}

/// Full G1 terminal parity tuple closing RecordedTrail-only blind spots (BUG-P5-17).
fn parity_tuple<'a, T, A, C>(
    trail: &'a T,
    final_checksum: u64,
    tables_hash: u64,
    timing_assist: A,
    commands: &'a [C],
) -> (&'a T, u64, u64, A, &'a [C]) {
    (trail, final_checksum, tables_hash, timing_assist, commands)
}

#[cfg(not(standalone_g1_test))]
fn main() {
    let scenario = find_scenario(&SCENARIOS, "cart-yard").unwrap();
    let (sim, _) = scenario.start(scenario.config).unwrap();
    let zone = sim.zone().unwrap();
    let saved = ZoneStart {
        checkpoint: Some("platform".into()),
        cleared: vec![zone.encounters()[0].id()],
    };
    let destination = zone.checkpoint("lane_end").unwrap();
    let flag = Name::new("g1-terminal");
    println!(
        "format ticks bytes file_xxh3 trail_end assist_state tables_off tables_wider return_state"
    );
    for version in [2_u32, 3, 4] {
        let start = RunStart {
            zone: (version == 4).then(|| saved.clone()),
            flags: if version == 3 {
                vec![(flag, 7)]
            } else {
                vec![]
            },
        };
        for ticks in [0_u32, 3] {
            let mut recording = Recording::starting_from(
                scenario,
                scenario.config,
                &LiveMoves::default(),
                &start,
                |_, _, _| Ok(()),
            )
            .unwrap();
            let mut idle = find_script("idle").unwrap();
            for _ in 0..ticks {
                recording.step(&mut idle).unwrap();
            }

            // Control with identical starting state and actions. Omitting the sole
            // command selects format 1 for the otherwise plain format-2 case.
            let absent = recording.so_far().encode();
            let (_, _, _) = parse_header_and_trailer(&absent);
            let pre = recording.simulation().checksum();
            let before = recording.simulation().tables_hash();
            assert_eq!(recording.simulation().timing_assist(), TimingAssist::Off);
            assert!(recording.set_timing_assist(TimingAssist::Wider));
            let post = recording.simulation().checksum();
            let after = recording.simulation().tables_hash();
            // TimingAssist enters the table identity only. A checksum-only
            // comparison would silently accept a dropped terminal command.
            assert_eq!(pre, post);
            assert_ne!(before, after);
            assert_eq!(recording.trail().ticks(), ticks);
            assert_eq!(recording.trail().end(), pre);
            let bytes = recording.so_far().encode();
            let (encoded_version, encoded_layout, file_hash) = parse_header_and_trailer(&bytes);
            assert_eq!(encoded_version, version);
            assert_eq!(encoded_layout, 1);
            let decoded = Replay::decode(&bytes).unwrap();
            assert_eq!(decoded.encode(), bytes);
            assert_eq!(decoded.tables_hash(), before);
            let assist = (ticks, ReplayCommand::TimingAssist(TimingAssist::Wider));
            assert_eq!(decoded.commands(), &[assist]);
            assert_eq!(decoded.starting_flags(), &start.flags);
            assert_eq!(decoded.zone_start(), start.zone.as_ref());
            let decoded_commands = decoded.commands().to_vec();
            let mut player = Player::new(decoded, &SCENARIOS).unwrap();
            assert_eq!(
                player.simulation().flags().get(flag),
                if version == 3 { 7 } else { 0 }
            );
            if version == 4 {
                assert_eq!(player.simulation().zone_start(), start.zone);
            }
            // A zero-length replay has reached its final boundary in Player::new.
            assert_eq!(
                player.simulation().timing_assist(),
                if ticks == 0 {
                    TimingAssist::Wider
                } else {
                    TimingAssist::Off
                }
            );
            player.run_to_end();
            assert_eq!(player.simulation().tick(), u64::from(ticks));
            let rec_parity = parity_tuple(
                recording.trail(),
                post,
                after,
                TimingAssist::Wider,
                &decoded_commands,
            );
            let play_parity = parity_tuple(
                player.trail(),
                player.simulation().checksum(),
                player.simulation().tables_hash(),
                player.simulation().timing_assist(),
                &decoded_commands,
            );
            assert_eq!(play_parity, rec_parity);
            assert!(!player.step());
            assert_eq!(player.simulation().checksum(), post);

            let absent_decoded = Replay::decode(&absent).unwrap();
            let absent_commands = absent_decoded.commands().to_vec();
            let mut control = Player::new(absent_decoded, &SCENARIOS).unwrap();
            control.run_to_end();
            assert_eq!(control.trail(), player.trail());
            let control_parity = parity_tuple(
                control.trail(),
                control.simulation().checksum(),
                control.simulation().tables_hash(),
                control.simulation().timing_assist(),
                &absent_commands,
            );
            assert_eq!(control.simulation().timing_assist(), TimingAssist::Off);
            assert_eq!(control.simulation().checksum(), pre);
            assert_eq!(control.simulation().tables_hash(), before);
            // Full parity tuple detects the terminal TimingAssist command despite equal trails.
            assert_ne!(control_parity, play_parity);

            // Same boundary, second command. Returning to a different checkpoint
            // changes the live state checksum and exposes a late trail sample.
            recording.return_to_checkpoint(destination).unwrap();
            let returned = recording.simulation().checksum();
            assert_ne!(returned, pre);
            let (replay, played) = recording.finish();
            let pair_bytes = replay.encode();
            let (_, _, _) = parse_header_and_trailer(&pair_bytes);
            let pair = Replay::decode(&pair_bytes).unwrap();
            let expected_pair_cmds = [assist, (ticks, ReplayCommand::ReturnTo(destination))];
            assert_eq!(pair.commands(), &expected_pair_cmds);
            let pair_commands = pair.commands().to_vec();
            let mut moved = Player::new(pair, &SCENARIOS).unwrap();
            moved.run_to_end();
            assert_eq!(moved.trail(), control.trail());
            assert_eq!(moved.simulation().tick(), u64::from(ticks));
            let expected_moved_parity = parity_tuple(
                &played.trail,
                returned,
                after,
                TimingAssist::Wider,
                &expected_pair_cmds,
            );
            let moved_parity = parity_tuple(
                moved.trail(),
                moved.simulation().checksum(),
                moved.simulation().tables_hash(),
                moved.simulation().timing_assist(),
                &pair_commands,
            );
            assert_eq!(moved_parity, expected_moved_parity);
            // Full parity tuple distinguishes moved from both control and single-command player.
            assert_ne!(moved_parity, control_parity);
            assert_ne!(moved_parity, play_parity);
            println!(
                "v{version} {ticks} {} {file_hash:016x} {pre:016x} {post:016x} {before:016x} {after:016x} {returned:016x}",
                bytes.len()
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_and_trailer_accepts_valid_replay_bytes() {
        let mut buf = Vec::new();
        buf.extend_from_slice(REPLAY_MAGIC);
        buf.extend_from_slice(&4u32.to_le_bytes());
        buf.extend_from_slice(&1u32.to_le_bytes());
        buf.extend_from_slice(&[0x55; 16]);
        buf.extend_from_slice(&0x0123_4567_89ab_cdefu64.to_le_bytes());
        assert_eq!(
            parse_header_and_trailer(&buf),
            (4, 1, 0x0123_4567_89ab_cdef)
        );
    }

    #[test]
    #[should_panic(expected = "shorter than minimum")]
    fn header_rejects_short_buffer() {
        parse_header_and_trailer(b"SREPLAY\0\x02\0\0\0");
    }

    #[test]
    #[should_panic(expected = "missing SREPLAY")]
    fn header_rejects_bad_magic() {
        let mut buf = vec![0u8; 32];
        buf[..8].copy_from_slice(b"BADMAGIC");
        parse_header_and_trailer(&buf);
    }

    #[test]
    fn parity_tuple_catches_terminal_command_and_checksum_blind_spots() {
        let trail = [0x1111u64, 0x2222u64];
        let control = parity_tuple(&trail, 0xaaaa, 0xbbbb, 0u8, &[] as &[u8]);
        let assist_only = parity_tuple(&trail, 0xaaaa, 0xcccc, 1u8, &[1u8]);
        let returned = parity_tuple(&trail, 0xdddd, 0xcccc, 1u8, &[1u8, 2u8]);
        // Identical trails, yet all three terminal states are strictly distinguished.
        assert_ne!(control, assist_only);
        assert_ne!(assist_only, returned);
        assert_ne!(control, returned);
    }
}
