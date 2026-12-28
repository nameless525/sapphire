//! Rational inversion of monotone L16 edge keys. Positions are UNORM16,
//! key states are in 1/256 units. Keep the upper bracket offline.
use crate::{Check, Cuts, Layer, B, Q};

pub struct Edge<'a> {
    pub axis: u8,
    pub keys: &'a [(u16, u16)],
}

impl Edge<'_> {
    /// Intersect each full cell with the guaranteed interior after one
    /// erosion. Slacks are in units of 1 / (n * 65535) along the rail.
    fn limits(&self, n: usize, margin: u16, high: bool) -> Check<[Cuts; 2]> {
        let keys = self.keys;
        if self.axis >= 8
            || !(2..=8).contains(&keys.len())
            || keys[0].0 != 0
            || keys[keys.len() - 1].0 != Q
        {
            return Err("edge domain");
        }
        for w in keys.windows(2) {
            if w[0].0 >= w[1].0
                || if high {
                    w[0].1 < w[1].1
                } else {
                    w[0].1 > w[1].1
                }
            {
                return Err("edge monotonicity");
            }
        }
        let mut limits = [[0; B]; 2];
        let [inside, outside] = &mut limits;
        for (i, (inner, outer)) in inside[..n].iter_mut().zip(outside).enumerate() {
            let boundary = (i + usize::from(high)) as i64 * i64::from(u16::MAX);
            let slack = |u: u16| {
                let delta = boundary - i64::from(u) * n as i64;
                (if high { -delta } else { delta }) - i64::from(margin) * n as i64
            };
            if slack(keys[keys.len() - 1].1) >= 0 {
                // Clamp at state 1 leaves an atom. Do not subtract the
                // 1/32 exposure guard from a fully covered endpoint.
                *inner = Q;
                *outer = Q;
            } else if slack(keys[0].1) >= 0 {
                let k = keys.partition_point(|&(_, u)| slack(u) >= 0);
                let (s, a) = keys[k - 1];
                let (t, b) = keys[k];
                let denominator = slack(a) - slack(b);
                let numerator = ((i64::from(s) - i64::from(Q / 32)) * denominator
                    + slack(a) * i64::from(t - s))
                .max(0);
                *inner = (numerator / denominator) as u16;
                *outer = ((numerator + denominator - 1) / denominator) as u16;
            }
        }
        Ok(limits)
    }
}

/// A zero margin is appropriate when already applied to the input.
/// For a common axis the more restrictive threshold wins.
pub fn bracket(n: usize, margin: u16, low: Edge<'_>, high: Edge<'_>) -> Check<[Layer; 2]> {
    if !(1..=B).contains(&n) {
        return Err("edge bands");
    }
    let u = low.limits(n, margin, false)?;
    let v = high.limits(n, margin, true)?;
    Ok(std::array::from_fn(|k| {
        if low.axis == high.axis {
            Layer::Single(low.axis, std::array::from_fn(|i| u[k][i].min(v[k][i])))
        } else {
            Layer::Pair(low.axis, u[k], high.axis, v[k])
        }
    }))
}
