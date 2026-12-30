//! What an elbow made of Jolt's own swing and twist does that the C ABI has no words for: its motor goes where it's told
//! only if it's told the turn from the forearm back to the upper arm, since the forearm is its first body; it takes a
//! pose for its bend, its stray and its turn, but for a small mix of them; and it has no more to solve than a hinge. That
//! it keeps to its limits is for `sapphire_physics`'s tests.

mod probe;

#[test]
fn an_elbow_is_driven_read_and_solved_as_its_file_says() {
    let broken = probe::broken("elbow", "elbow", &[]);
    let asked: Vec<_> = broken.keys().map(String::as_str).collect();
    let held = ["motor/back-to-the-parent", "reads/with-a-stray", "reads/without-a-stray", "rows"];
    assert_eq!(asked, [held[0], "motor/on-to-the-child", held[1], held[2], held[3]]);
    assert!(held.iter().all(|name| broken[*name] == 0), "{broken:?}");
    assert!(broken["motor/on-to-the-child"] > 0, "the probe can't tell the two apart: {broken:?}");
}
