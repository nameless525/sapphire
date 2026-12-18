//! The patch rehearsal's phases (`examples/patch_phases.rs`, exit test 8) over a tiny release in two parts, from a
//! localhost host: one part fetched, installed and kept, and the next launch finds it current.

mod common;
#[allow(dead_code, reason = "its `main` is the example's")]
#[path = "../examples/patch_phases.rs"]
mod patch_phases;

use common::server::Host;
use common::{EXPIRES, TRUSTED, TestDir, district};

#[test]
fn the_rehearsals_phases_take_a_patch_to_one_part_of_two() {
    let dir = TestDir::new("phases");
    let (first, second) = (district(2, false), district(2, true));
    let (shipped, patch) = (dir.join("shipped"), dir.join("patch"));
    first.write_install(&shipped, 1);
    let host = Host::start(second.host(&second.signed(2, EXPIRES, TRUSTED)));

    let counts = patch_phases::run(&shipped, &patch, &host.url()).expect("takes the patch");
    let part = second.packs["zone_district.1"].len() as u64;
    assert_eq!((counts.installed_packs, counts.installed_bytes), (1, part), "asset 5 is in part 5 % 2");
    assert!(counts.received < part / 4, "one block of 32 and the tables: {} of {part}", counts.received);
    assert!(
        (part..part + part / 4).contains(&counts.settled),
        "the part and its manifest: {}",
        counts.settled
    );

    assert!(counts.held_before_clear > counts.settled, "staging still overlapped the install");

    // The same host again: the patched app is current, which a rehearsal says rather than time nothing.
    let again = patch_phases::run(&shipped, &patch, &host.url()).expect_err("nothing newer");
    assert!(again.to_string().contains("nothing newer"), "{again}");
}
