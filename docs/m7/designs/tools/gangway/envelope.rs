//! Uniform existence test for every immutable Quay roster inside the
//! measured range. Individual choices still use the actual pair of lines.
use crate::motion::finish;
use crate::plan::{Offer, Rider, Tick, CELLS, EMPTY, HORIZON, K, N};

pub const C: Tick = 528;
const FIRST: Tick = 3300;
const PERIOD: Tick = 240;
pub const LAST_READY: Tick = 45;

pub fn promised(j: usize) -> Tick {
    FIRST + PERIOD * j as Tick
}

pub fn verify() -> ([Tick; K + 1], Tick) {
    // One full pair, latest releases, longest allowed reaction lags.
    // Removing a suffix of either line cannot make the first feasible
    // policy fail. Playback of the skipped starts can be replaced by waits.
    let lines: [[Rider; N]; 2] = std::array::from_fn(|side| {
        std::array::from_fn(|j| {
            let key = 1 + (2 * j + side) as u64;
            Rider {
                id: key,
                ticket: key,
                release: LAST_READY,
                deadline: promised(j),
                lag: 18,
            }
        })
    });
    let mut work = vec![EMPTY; CELLS];
    let mut compact = crate::strips::Work::new();
    let mut latest = [0; K + 1];
    for (duration, limit) in [(C, 432), (721, 46), (722, -1)] {
        let offer = Offer {
            lines: [&lines[0], &lines[1]],
            holds: K,
            duration,
        };
        let table = offer.compile(&mut work).unwrap();
        let b = table.bounds([0; 2], K).unwrap()[0];
        assert_eq!(b, limit);
        assert_eq!(compact.open(offer).unwrap().is_some(), b >= 0);
        if duration == C {
            latest = std::array::from_fn(|k| table.bounds([0; 2], k).unwrap()[0]);
            assert_eq!(latest, [2256, 1374, 432]);
        }
    }
    let last = (0..N).map(|j| promised(j) + finish(N, j)).max().unwrap();
    assert_eq!(last, 18924);
    assert!(last <= HORIZON);
    (latest, last)
}
