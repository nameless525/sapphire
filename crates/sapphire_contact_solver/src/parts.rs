//! Which members of a step have to do with each other.
//!
//! Two whom a row joins, be it a hold, a facing or a pair of capsules that are near, are of one part, and so is whoever
//! either of them is joined to. The matrix solves parts that nothing joins as if each were alone. So each takes its step
//! by itself too: how much of it, how long it may be, and whether it was the last. A hand that swings to and fro says
//! nothing of two people who stand apart from it.

use crate::real::Real;
use crate::rows::{MEMBERS, Push, Row};

/// The part that each member is of, by the lowest number in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Parts([u8; MEMBERS]);

impl Parts {
    /// What `rows` join, whether they are in force or not: one that's let go may be taken up again, and a part shouldn't
    /// come and go with it.
    pub fn of<R>(rows: &[Row<R>]) -> Self {
        let mut parts = std::array::from_fn(|m| m as u8);
        for row in rows {
            let Push::Ends([Some(a), Some(b)]) = &row.push else { continue };
            let [a, b] = [a, b].map(|end| parts[end.on.member()]);
            if a != b {
                parts.iter_mut().filter(|part| **part == a.max(b)).for_each(|part| *part = a.min(b));
            }
        }
        Self(parts)
    }

    /// The part that `member` is of.
    pub fn part(&self, member: usize) -> usize {
        self.0[member].into()
    }

    /// Everybody who is of a part with one of `members`, a bit each.
    pub fn with(&self, members: u8) -> u8 {
        let of = |members: u8| (0..MEMBERS).filter(move |m| members >> m & 1 != 0);
        let parts = of(members).fold(0, |parts, m| parts | 1 << self.0[m]);
        of(u8::MAX).filter(|&m| parts >> self.0[m] & 1 != 0).fold(0, |all, m| all | 1 << m)
    }

    /// The most that anybody of each member's part has.
    pub fn most<R: Real>(&self, each: &[R; MEMBERS]) -> [R; MEMBERS] {
        let mut most = [R::ZERO; MEMBERS];
        for (m, &one) in each.iter().enumerate() {
            let most = &mut most[self.part(m)];
            *most = most.max(one);
        }
        std::array::from_fn(|m| most[self.part(m)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::{Dice, heap, leaning, ring_of_six, row};
    use crate::report::Room;
    use crate::solve::Work;

    /// Joins by hand what `rows` join, one after the other until nothing changes.
    fn joined(rows: &[Row<f64>]) -> [u8; MEMBERS] {
        let mut with: [u8; MEMBERS] = std::array::from_fn(|m| 1 << m);
        for _ in 0..MEMBERS {
            for row in rows {
                if let Push::Ends([Some(a), Some(b)]) = &row.push {
                    let both = with[a.on.member()] | with[b.on.member()];
                    (0..MEMBERS).filter(|m| both >> m & 1 != 0).for_each(|m| with[m] = both);
                }
            }
        }
        with
    }

    #[test]
    fn a_part_is_all_whom_rows_join_in_any_order() {
        let mut dice = Dice(3);
        let mut scenes = vec![leaning(), ring_of_six(), row(5)];
        // Few and wide apart, so that some have nothing to do with the others.
        scenes.extend((0..40).map(|_| {
            let mut scene = heap(&mut dice, 7, 2.5, 0.2);
            let feet = 7 * 4;
            scene.goals.truncate(feet + 3);
            scene
        }));
        let mut seen = [0; MEMBERS + 1];
        for scene in &scenes {
            let mut work = Work::<f64>::new(Room::EIGHT);
            scene.problem(0, |problem| work.solve(problem)).expect("solved");
            let mut rows = work.rows.list.clone();
            let wanted = joined(&rows);
            let people = scene.targets.len();
            let mut count = 0;
            for turned in 0..rows.len() {
                rows.rotate_left(1);
                if turned % 2 == 0 {
                    rows.reverse();
                }
                let parts = Parts::of(&rows);
                assert_eq!(std::array::from_fn(|m| parts.with(1 << m)), wanted);
                assert!((0..MEMBERS).all(|m| parts.part(m) == wanted[m].trailing_zeros() as usize));
                count = (0..people).filter(|&m| parts.part(m) == m).count();
            }
            seen[count] += 1;
        }
        assert!(seen[1] > 2 && seen[2..].iter().filter(|&&scenes| scenes > 2).count() > 2, "{seen:?}");
    }
}
