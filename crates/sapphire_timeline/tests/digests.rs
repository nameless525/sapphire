//! Every committed timeline's simulation digest, pinned: what its replays and `tables_hash` read. A
//! change to the presentation half (M5 C5's faces and looks, a shot's focus) must leave each of these
//! exactly as it was; a change that moves one moves replays, and belongs in a change that says so.

use sapphire_timeline::TimelineDocument;

/// Each committed document, and its digest as it cooked before timeline version 2. None of the shipped
/// three changed, and the cinematic's is the one `cooked.rs` pins too; the cutscene gained faces and looks.
/// A document added since is pinned as it first cooked (M6 B8's close-up, M7 Q5's handshake).
const PINNED: &[(&str, &str, u64)] = &[
    (
        "ultimate",
        include_str!("../../../content/combat/player/ultimate.timeline.ron"),
        5_164_331_536_619_791_185,
    ),
    (
        "square_look",
        include_str!("../../../content/sequences/square_look.timeline.ron"),
        14_166_511_957_577_999_600,
    ),
    (
        "court_gate",
        include_str!("../../../content/zones/lantern_ward/court_gate.timeline.ron"),
        13_393_692_722_777_780_803,
    ),
    (
        "dialogue_closeup",
        include_str!("../../../content/sequences/dialogue_closeup.timeline.ron"),
        18_282_223_013_957_417_243,
    ),
    (
        "square_handshake",
        include_str!("../../../content/sequences/square_handshake.timeline.ron"),
        14_166_511_957_577_999_600,
    ),
    ("cinematic", include_str!("../test_content/cinematic.timeline.ron"), 2_869_729_819_227_249_548),
    ("cutscene", include_str!("../test_content/cutscene.timeline.ron"), 14_018_787_872_005_434_949),
];

/// M7 Q1: every shipped timeline says version 5, and is what it was as version 4: that version added only the lane
/// of holds, which none of them has.
#[test]
fn a_version_4_timeline_has_no_holds() {
    for &(name, text, _) in &PINNED[..4] {
        let as_it_was = text.replacen("\n    version: 5,\n", "\n    version: 4,\n", 1);
        assert_ne!(as_it_was, text, "{name} is shipped at version 5");
        let read =
            |text: &str| TimelineDocument::from_ron(text).unwrap_or_else(|error| panic!("{name}: {error}"));
        let old = read(&as_it_was);
        assert!(old.holds.is_empty(), "{name}");
        assert_eq!(old, read(text), "{name}");
    }
}

#[test]
fn every_committed_timelines_digest_is_pinned() {
    let found: Vec<(&str, u64)> = PINNED
        .iter()
        .map(|&(name, text, _)| {
            let document = TimelineDocument::from_ron(text).unwrap_or_else(|error| panic!("{name}: {error}"));
            (name, document.cook().unwrap_or_else(|error| panic!("{name}: {error}")).simulation.digest())
        })
        .collect();
    let pinned: Vec<(&str, u64)> = PINNED.iter().map(|&(name, _, digest)| (name, digest)).collect();
    assert_eq!(found, pinned, "a timeline's simulation digest moved: every replay that plays it moves too");
}
