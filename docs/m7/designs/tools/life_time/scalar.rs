//! Test and benchmark reference. Use one closed-form step per rate segment.
//! This module is excluded from the bounded library.
use life_time::{Band, Needs, Query, Segment, Stop, FULL};

pub struct Scalar<'a> {
    segments: &'a [Segment],
    bands: [Band; 7],
    period: u64,
}

impl<'a> Scalar<'a> {
    pub fn new(segments: &'a [Segment], bands: [Band; 7]) -> Self {
        assert!(!segments.is_empty());
        assert!(bands.iter().all(|g| g.lo <= g.hi && g.hi <= FULL));
        let mut period = 0_u64;
        for s in segments {
            assert!(s.seconds > 0);
            period = period.checked_add(s.seconds).unwrap();
        }
        Self {
            segments,
            bands,
            period,
        }
    }

    fn outside(&self, q: Needs) -> u8 {
        let mut mask = 0;
        for (i, &n) in q.iter().enumerate() {
            if !(self.bands[i].lo..=self.bands[i].hi).contains(&n) {
                mask |= 1 << i;
            }
        }
        mask
    }

    pub fn project(&self, input: Query) -> (Stop, usize) {
        let Query {
            origin,
            now,
            mut q,
            through,
        } = input;
        assert!(origin <= now && now <= through);
        assert!(q.iter().all(|&x| x <= FULL));
        let mut at = now;
        let mut hit = self.outside(q);
        let mut visits = 0;
        let mut phase = (now - origin) % self.period;
        let mut iter = self.segments.iter().cycle();
        while hit == 0 && at < through {
            let s = iter.next().unwrap();
            visits += 1;
            if phase >= s.seconds {
                phase -= s.seconds;
                continue;
            }
            let dt = (through - at).min(s.seconds - phase);
            phase = 0;
            // A nonzero rate reaches a rail within FULL seconds.
            let n = dt.min(FULL.into()) as i32;
            let mut next = [0; 7];
            for i in 0..7 {
                next[i] = (i32::from(q[i]) + i32::from(s.rate[i]) * n).clamp(0, FULL.into()) as u16;
            }
            hit = self.outside(next);
            if hit == 0 {
                at += dt;
                q = next;
            } else {
                // Independent integer-ceiling implementation for crossing lanes.
                let mut first = u32::MAX;
                for (i, g) in self.bands.iter().enumerate() {
                    if hit & (1 << i) != 0 {
                        let target = if next[i] < g.lo { g.lo - 1 } else { g.hi + 1 };
                        let gap = u32::from(q[i].abs_diff(target));
                        let speed = i32::from(s.rate[i]).unsigned_abs();
                        first = first.min((gap + speed - 1) / speed);
                    }
                }
                for (v, &r) in q.iter_mut().zip(&s.rate) {
                    *v = (i64::from(*v) + i64::from(first) * i64::from(r)).clamp(0, FULL.into())
                        as u16;
                }
                hit = self.outside(q);
                at += u64::from(first);
            }
        }
        (Stop { at, q, hit }, visits)
    }
}
