//! The grass ring about a moving eye: chunks entering, leaving past the margin, the frame's cap, nearest first.

use super::*;

/// One follow: the chunks started and dropped, every one ready.
fn follow(ring: &mut GrassRing, eye: [f32; 2], radius: f32, budget: u32) -> (Vec<[i32; 2]>, Vec<[i32; 2]>) {
    let (mut start, mut dropped) = (Vec::new(), Vec::new());
    ring.follow(eye, radius, budget, |_| true, &mut start, &mut dropped);
    (start, dropped)
}

/// Follows until nothing is left to start, placing each chunk as the next frame's host would.
fn settle(ring: &mut GrassRing, eye: [f32; 2], radius: f32, budget: u32) -> usize {
    let mut frames = 0;
    loop {
        let (start, _) = follow(ring, eye, radius, budget);
        assert!(start.len() <= budget as usize, "the cap");
        for chunk in start {
            assert!(ring.placed(chunk));
        }
        frames += 1;
        if ring.settled() {
            return frames;
        }
        assert!(frames < 100, "never settles");
    }
}

/// Every chunk whose square comes within the radius is wanted, at most the budget a frame, nearest first;
/// once each is placed the ring is settled.
#[test]
fn a_ring_places_its_chunks_nearest_first_within_the_cap() {
    let mut ring = GrassRing::default();
    let eye = [8.0, 8.0];
    let (first, dropped) = follow(&mut ring, eye, 60.0, 8);
    assert!(dropped.is_empty());
    assert_eq!(first.len(), 8, "the cap");
    assert_eq!(first[0], [0, 0], "the eye's own chunk first");
    let near = |chunk: [i32; 2]| distance_squared(eye, chunk);
    assert!(first.windows(2).all(|pair| near(pair[0]) <= near(pair[1])), "nearest first: {first:?}");
    let stats = ring.stats();
    assert_eq!((stats.started, stats.placing, stats.placed), (8, 8, 0));
    assert!(!ring.settled(), "placing");
    for chunk in first {
        assert!(ring.placed(chunk));
    }
    let frames = settle(&mut ring, eye, 60.0, 8);
    // Chunks within 60 m of a point in the middle of chunk (0, 0): 7 a side either way, less the corners.
    // The last follow's placed and placing: each placed since.
    let held = (ring.stats().placed + ring.stats().placing) as usize;
    assert!(held > 40 && held < 80, "{held} chunks");
    assert_eq!(frames, (held - 8).div_ceil(8), "8 a frame of {held}");
    assert!(ring.settled());
}

/// An eye moving east lets go of chunks only once they're past the radius and the margin, and starts the ones
/// it comes within the radius of; one let go of while it's placed is forgotten when its plants come.
#[test]
fn a_moving_eye_enters_and_leaves_chunks_past_the_margin() {
    let mut ring = GrassRing::default();
    settle(&mut ring, [8.0, 8.0], 40.0, 64);
    let held_at_start = ring.stats().placed + ring.stats().placing;
    // 6 m east: nothing is past the radius and the margin yet.
    let (start, dropped) = follow(&mut ring, [14.0, 8.0], 40.0, 64);
    assert!(dropped.is_empty(), "within the margin: {dropped:?}");
    assert!(start.contains(&[3, 1]), "(3, 1)'s nearest corner came within 40 m: {start:?}");
    for chunk in &start {
        ring.placed(*chunk);
    }
    // 12 m on: chunk (−2, −2), 34 m from the start, is 48.4 m away, past 40 and 8.
    let (start, dropped) = follow(&mut ring, [26.0, 8.0], 40.0, 64);
    assert!(dropped.contains(&[-2, -2]), "{dropped:?}");
    assert!(dropped.iter().all(|&chunk| distance_squared([26.0, 8.0], chunk) > 48.0 * 48.0));
    assert_eq!(ring.stats().dropped as usize, dropped.len());
    assert!(!start.is_empty());
    // Back to the start: a chunk started on the way out and let go of before it came is forgotten.
    let (_, dropped) = follow(&mut ring, [400.0, 8.0], 40.0, 64);
    assert!(dropped.len() >= start.len());
    assert!(!ring.placed(start[0]), "let go of while placing");
    let frames = settle(&mut ring, [8.0, 8.0], 40.0, 64);
    assert_eq!(frames, 1, "all at once, within its budget");
    assert_eq!(ring.stats().placed + ring.stats().placing, held_at_start, "the same ring again");
}

/// A chunk not ready (what it's placed among isn't in) waits, without taking the budget from one that is; a
/// radius of 0 holds nothing; a clear forgets everything.
#[test]
fn a_chunk_not_ready_waits_and_no_radius_holds_nothing() {
    let mut ring = GrassRing::default();
    let (mut start, mut dropped) = (Vec::new(), Vec::new());
    ring.follow([8.0, 8.0], 20.0, 4, |chunk| chunk != [0, 0], &mut start, &mut dropped);
    assert_eq!(start.len(), 4);
    assert!(!start.contains(&[0, 0]));
    assert!(ring.stats().waiting > 0);
    for chunk in start {
        ring.placed(chunk);
    }
    settle(&mut ring, [8.0, 8.0], 20.0, 4);
    let (start, dropped) = follow(&mut ring, [8.0, 8.0], 0.0, 4);
    assert!(start.is_empty());
    assert_eq!(dropped.len() as u32, ring.stats().dropped);
    assert!(ring.settled() && ring.stats().placed == 0);
    follow(&mut ring, [8.0, 8.0], 20.0, 4);
    ring.clear();
    assert!(ring.settled() && ring.stats() == RingStats::default());
}

/// M6 W14c (line 42's review): a chunk whose ground a live terrain push changed is placed again, placed or still
/// placing, within the frame's budget, nearest first; the rest stay as they are, and the ring isn't settled until
/// it has been.
#[test]
fn a_chunk_marked_again_is_placed_again_within_the_cap() {
    let mut ring = GrassRing::default();
    let eye = [8.0, 8.0];
    settle(&mut ring, eye, 40.0, 8);
    let (none, _) = follow(&mut ring, eye, 40.0, 8);
    assert!(none.is_empty(), "settled: nothing to start");
    let held = ring.stats().placed;
    // The push changed the ground of the chunks with x of 1 or 2.
    let pushed = |chunk: [i32; 2]| (1..=2).contains(&chunk[0]);
    let marked = ring.again(pushed);
    assert!(marked > 4, "{marked} chunks");
    assert!(!ring.settled(), "chunks to place again");
    let (first, dropped) = follow(&mut ring, eye, 40.0, 4);
    assert!(dropped.is_empty());
    assert_eq!(first.len(), 4, "the cap");
    assert!(first.iter().all(|&chunk| pushed(chunk)), "{first:?}");
    let near = |chunk: [i32; 2]| distance_squared(eye, chunk);
    assert!(first.windows(2).all(|pair| near(pair[0]) <= near(pair[1])), "nearest first: {first:?}");
    let mut again = first;
    for chunk in &again {
        assert!(ring.placed(*chunk));
    }
    loop {
        let (start, _) = follow(&mut ring, eye, 40.0, 4);
        if start.is_empty() {
            break;
        }
        for chunk in &start {
            assert!(ring.placed(*chunk));
        }
        again.extend(start);
    }
    assert_eq!(again.len() as u32, marked, "each placed again once");
    assert!(again.iter().all(|&chunk| pushed(chunk)));
    assert!(ring.settled());
    assert_eq!(ring.stats().placed, held, "none lost, none added");

    // One still placing when it's marked comes again too: its first plants are the host's to forget.
    let far = [200.0, 8.0];
    let (start, _) = follow(&mut ring, far, 40.0, 1);
    let placing = start[0];
    assert_eq!(ring.again(|chunk| chunk == placing), 1);
    follow(&mut ring, far, 40.0, 0);
    assert_eq!(ring.stats().placed, 0, "no plants arrived before the invalidation");
    let (start, _) = follow(&mut ring, far, 40.0, 1);
    assert_eq!(start, vec![placing], "started again, nearest first");
    assert!(ring.placed(placing));
    ring.again(|chunk| chunk == placing);
    follow(&mut ring, far, 40.0, 1);
    assert_eq!((ring.stats().placed, ring.stats().placing), (1, 1), "old plants stay during refresh");
}
