//! Host-only direct Bellman comparison. Store the minimum number of changes
//! for each angle and speed. Enumerate only the set bits in each transition.
use crate::solve::*;

pub const MISS: u8 = MAX_CHANGES as u8 + 1;
pub type Direct = [[u8; 64]; 5];

pub fn table(edges: &[Edges], angle: i32, data: &mut [Direct]) {
    let last = edges.len();
    data[last] = [[MISS; 64]; 5];
    data[last][2][(angle + 32) as usize] = 0;
    for t in (0..last).rev() {
        let mut out = [[MISS; 64]; 5];
        for ((i, j), mut mask) in TRANS.into_iter().zip(edges[t].0) {
            while mask != 0 {
                let code = mask.trailing_zeros() as usize;
                mask &= mask - 1;
                let target = code as i32 + i as i32 + j as i32 - 4;
                if (0..64).contains(&target) {
                    let cost = data[t + 1][j][target as usize] + i.abs_diff(j) as u8;
                    out[i][code] = out[i][code].min(cost);
                }
            }
        }
        data[t] = out;
    }
}

pub fn compare(rows: &[Budget], data: &[Direct]) {
    assert_eq!(rows.len(), data.len());
    for (budget, values) in rows.iter().zip(data) {
        for (i, row) in values.iter().enumerate() {
            for (c, &cost) in row.iter().enumerate() {
                let s = State::new(c as i32 - 32, i as i32 - 2).unwrap();
                assert_eq!(budget.cost(s), (cost < MISS).then_some(usize::from(cost)));
            }
        }
    }
}
