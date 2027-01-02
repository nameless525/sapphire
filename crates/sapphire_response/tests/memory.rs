//! What a response takes from the system, Jolt's side with it, against `docs/m7/designs/m7-capacity.md`. A binary of its
//! own, so that nothing else asks for memory meanwhile, and on macOS alone, which says how much is in use.

#![cfg(target_os = "macos")]

use std::ffi::c_void;
use std::ptr;

use sapphire_response::Response;

#[repr(C)]
#[derive(Default)]
struct Statistics {
    blocks: u32,
    used: usize,
    most: usize,
    held: usize,
}

unsafe extern "C" {
    fn malloc_zone_statistics(zone: *mut c_void, into: *mut Statistics);
}

/// The bytes in use, as the system rounds each block up.
fn used() -> usize {
    let mut all = Statistics::default();
    // SAFETY: no zone means all of them, and `all` is laid out as `malloc_statistics_t` and valid for the call.
    unsafe { malloc_zone_statistics(ptr::null_mut(), &mut all) };
    all.used
}

#[test]
fn a_response_takes_what_its_page_says() {
    // Jolt's own tables, which are there once.
    drop(Response::new(2).expect("a solver"));
    for (members, page) in [(2, 437_904), (4, 745_040), (6, 1_002_704)] {
        let before = used();
        let response = Response::new(members).expect("a solver");
        let took = used() - before;
        // Another system may round otherwise, but not by a hundredth.
        assert!(took.abs_diff(page) <= page / 100, "{members} members take {took} bytes");
        drop(response);
    }
}
