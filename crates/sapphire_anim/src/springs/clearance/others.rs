//! Everybody else, for the turns of her strands (M7 R1): the capsules that the springs are told of
//! ([`SpringBones::set_others`](crate::SpringBones::set_others)), asked after behind her own arms, in the chest's space.
//!
//! They're placed anew with every update, and not with the shirt as her arms are: a tier that poses the shirt every eighth tick
//! would have a strand turn out of where somebody was. Each strand asks first who comes near it at all, as far as its solve may
//! turn it, and each of its probes then which of those. Neither changes a bit of what it measures.

use sapphire_math::{Affine3A, Quat, Vec3};

use super::super::others::{MAX_OUTSIDE, Outside, Round, Taper};
use super::{ClearanceMeasures, LIMB_GAP, LINK_RADIUS, LOOKAHEAD_TICKS, Probe, REACH_SLACK};

/// A bit for each of them.
type Mask = u16;
const _: () = assert!(MAX_OUTSIDE <= Mask::BITS as usize);

/// A metre round the chest in steps of 1/32 m, along one axis. Whoever is further out counts as being at its end, which only
/// adds to who may be near.
const CELLS: usize = 32;

fn cell(x: f32) -> usize {
    (((x + 0.5) * CELLS as f32) as usize).min(CELLS - 1)
}

/// Who begins in a cell or before it, and who ends in it or after, along one axis. So two reads say who's in a stretch of it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Row {
    begun: [Mask; CELLS],
    ending: [Mask; CELLS],
}

impl Row {
    const EMPTY: Self = Self { begun: [0; CELLS], ending: [0; CELLS] };

    fn within(&self, from: f32, to: f32) -> Mask {
        self.begun[cell(to)] & self.ending[cell(from)]
    }
}

/// Everybody else in the chest's space, each at the place of its bit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Shapes {
    shapes: [Taper; MAX_OUTSIDE],
    rows: [Row; 3],
    count: usize,
}

impl Shapes {
    pub(super) const NOBODY: Self =
        Self { shapes: [Taper::EMPTY; MAX_OUTSIDE], rows: [Row::EMPTY; 3], count: 0 };

    pub(super) fn is_empty(&self) -> bool {
        self.count == 0
    }

    fn set(&mut self, rounds: &[Round]) {
        self.count = rounds.len();
        if rounds.is_empty() {
            return;
        }
        self.rows = [Row::EMPTY; 3];
        for (at, round) in rounds.iter().enumerate() {
            self.shapes[at] = Taper::of(round, 0.0);
            for (axis, row) in self.rows.iter_mut().enumerate() {
                let end = |end: usize, way: f32| round.ends[end][axis] + way * round.radii[end];
                row.begun[cell(end(0, -1.0).min(end(1, -1.0)))] |= 1 << at;
                row.ending[cell(end(0, 1.0).max(end(1, 1.0)))] |= 1 << at;
            }
        }
        for row in &mut self.rows {
            for at in 1..CELLS {
                row.begun[at] |= row.begun[at - 1];
                row.ending[CELLS - 1 - at] |= row.ending[CELLS - at];
            }
        }
    }

    /// Fills `masks` with who each of `probes` can come to as the strand turns by `turn` radians at most from `held`, and keeps
    /// only the probes that `keeps` does or that can come to somebody.
    pub(super) fn cull(
        &self,
        probes: &mut Vec<Probe>,
        masks: &mut Vec<Mask>,
        held: Quat,
        turn: f32,
        measures: &mut ClearanceMeasures,
        mut keeps: impl FnMut(&Probe) -> bool,
    ) {
        masks.clear();
        probes.retain(|probe| {
            let mask = self.near(probe, held, turn, measures);
            let is_kept = mask != 0 || keeps(probe);
            if is_kept {
                masks.push(mask);
            }
            is_kept
        });
    }

    /// Fills `masks` with whom each of `probes` lies in or may for rounding, as the strand hangs by `held`.
    pub(super) fn ask(
        &self,
        probes: &[Probe],
        masks: &mut Vec<Mask>,
        held: Quat,
        measures: &mut ClearanceMeasures,
    ) {
        masks.clear();
        masks.extend(probes.iter().map(|probe| self.near(probe, held, 0.0, measures)));
    }

    /// Who `probe` can lie in once its strand has turned by at most `turn` radians from `held`.
    fn near(&self, probe: &Probe, held: Quat, turn: f32, measures: &mut ClearanceMeasures) -> Mask {
        if self.is_empty() {
            return 0;
        }
        let point = probe.fixed + held * probe.rotating;
        let reach = probe.radius + LIMB_GAP + REACH_SLACK + turn * probe.rotating.length();
        let about = (self.rows.iter().zip(point.to_array()))
            .fold(Mask::MAX, |about, (row, at)| about & row.within(at - reach, at + reach));
        bits(about).fold(0, |mask, at| {
            measures.limb_tests += 1;
            let (middle, radius) = self.shapes[at].nearest(point);
            let is_near = point.distance_squared(middle) <= (radius + reach).powi(2);
            mask | Mask::from(is_near) << at
        })
    }

    /// Whether anybody may come to a probe in the box from `low` to `high`.
    pub(super) fn is_about(&self, [low, high]: [Vec3; 2]) -> bool {
        let reach = LINK_RADIUS + LIMB_GAP;
        let along = self.rows.iter().zip(low.to_array()).zip(high.to_array());
        along.fold(Mask::MAX, |about, ((row, low), high)| about & row.within(low - reach, high + reach)) != 0
    }

    /// How deep the deepest of `probes` lies in anybody, for a strand turned by `rotation`.
    pub(super) fn deepest(&self, probes: &[Probe], rotation: Quat, measures: &mut ClearanceMeasures) -> f32 {
        let deep = probes.iter().map(|probe| {
            let mask = self.near(probe, rotation, 0.0, measures);
            self.depth(mask, probe.fixed + rotation * probe.rotating, probe.radius, measures)
        });
        deep.fold(0.0, f32::max)
    }

    /// The turn that takes the deepest of `probes` in anybody out of them, straight away from them, for a strand turned by
    /// `rotation`. None when none of them lies in anybody.
    pub(super) fn way_out(
        &self,
        probes: &[Probe],
        masks: &[Mask],
        rotation: Quat,
        measures: &mut ClearanceMeasures,
    ) -> Option<Quat> {
        let mut deepest = (0.0, Vec3::ZERO, Vec3::ZERO);
        for (probe, &mask) in probes.iter().zip(masks).filter(|&(_, &mask)| mask != 0) {
            let arm = rotation * probe.rotating;
            for at in bits(mask) {
                measures.limb_tests += 1;
                let away = probe.fixed + arm - self.shapes[at].nearest(probe.fixed + arm).0;
                let deep =
                    self.shapes[at].nearest(probe.fixed + arm).1 + probe.radius + LIMB_GAP - away.length();
                if deep > deepest.0 {
                    deepest = (deep, arm, away);
                }
            }
        }
        let (deep, arm, away) = deepest;
        let axis = arm.cross(away).try_normalize()?;
        let lever = axis.cross(arm);
        let goes = lever.dot(away.try_normalize()?);
        (deep > 0.0 && goes > 0.01).then(|| Quat::from_axis_angle(axis, (deep + WAY_OUT_SPARE) / goes))
    }

    /// How deep a ball at `point` lies in whom `mask` has, the deepest of them, by what counts as lying in an arm.
    pub(super) fn depth(
        &self,
        mask: Mask,
        point: Vec3,
        radius: f32,
        measures: &mut ClearanceMeasures,
    ) -> f32 {
        bits(mask).fold(0.0, |deep: f32, at| {
            measures.limb_tests += 1;
            let (middle, thick) = self.shapes[at].nearest(point);
            deep.max(thick + radius + LIMB_GAP - point.distance(middle))
        })
    }
}

fn bits(mut mask: Mask) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        let at = mask.trailing_zeros() as usize;
        (mask != 0).then(|| {
            mask &= mask - 1;
            at
        })
    })
}

/// How far past somebody's surface [`Shapes::way_out`] takes a probe, in metres.
const WAY_OUT_SPARE: f32 = 0.0005;

const NOWHERE: Outside = Outside { key: 0, ends: [Vec3::ZERO; 2], radii: [0.0; 2] };
const STILL: Round = Round { ends: [Vec3::ZERO; 2], radii: [0.0; 2] };

/// Everybody else as the last update had them.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Around {
    /// By key, in the model's space.
    told: [Outside; MAX_OUTSIDE],
    count: usize,
    /// Where each of them was in the chest's space as it was last placed, by key.
    was: [(u64, Round); MAX_OUTSIDE],
    was_count: usize,
    pub(super) now: Shapes,
    /// Where they're going to be as far ahead as the shirt's forecast looks.
    pub(super) ahead: Shapes,
}

impl Around {
    pub(super) const NOBODY: Self = Self {
        told: [NOWHERE; MAX_OUTSIDE],
        count: 0,
        was: [(0, STILL); MAX_OUTSIDE],
        was_count: 0,
        now: Shapes::NOBODY,
        ahead: Shapes::NOBODY,
    };

    pub(super) fn tell(&mut self, told: &[Outside]) {
        self.count = told.len();
        self.told[..told.len()].copy_from_slice(told);
    }

    /// Forgets how they moved.
    pub(super) fn forget(&mut self) {
        self.was_count = 0;
    }

    /// Places everybody in the chest's space, `span` ticks after the last time.
    pub(super) fn place(&mut self, chest_from_model: Affine3A, span: f32) {
        if self.count == 0 {
            self.was_count = 0;
            (self.now.count, self.ahead.count) = (0, 0);
            return;
        }
        let scale = chest_from_model.matrix3.x_axis.length();
        let (mut now, mut ahead) = ([STILL; MAX_OUTSIDE], [STILL; MAX_OUTSIDE]);
        for (at, told) in self.told[..self.count].iter().enumerate() {
            now[at] = Round {
                ends: told.ends.map(|end| chest_from_model.transform_point3(end)),
                radii: told.radii.map(|radius| radius * scale),
            };
            ahead[at] = now[at];
            let before = self.was[..self.was_count].binary_search_by_key(&told.key, |&(key, _)| key);
            if let Ok(before) = before
                && span > 0.0
            {
                for (end, was) in ahead[at].ends.iter_mut().zip(self.was[before].1.ends) {
                    *end += ((*end - was) * (LOOKAHEAD_TICKS / span)).clamp_length_max(0.07);
                }
            }
        }
        self.now.set(&now[..self.count]);
        self.ahead.set(&ahead[..self.count]);
        if span <= 0.0 {
            // Nothing says how long this took, so the next time it's told from when they were last placed.
            return;
        }
        self.was_count = self.count;
        for ((was, told), now) in self.was.iter_mut().zip(&self.told[..self.count]).zip(now) {
            *was = (told.key, now);
        }
    }
}

#[cfg(test)]
mod tests {
    use sapphire_math::{Pcg32, det};

    use super::*;

    fn range(rng: &mut Pcg32, low: f32, high: f32) -> f32 {
        low + (high - low) * rng.unit_f32()
    }

    fn somewhere(rng: &mut Pcg32, far: f32) -> Vec3 {
        Vec3::from_array(std::array::from_fn(|_| range(rng, -far, far)))
    }

    fn some(rng: &mut Pcg32, count: usize) -> [Round; MAX_OUTSIDE] {
        std::array::from_fn(|at| {
            let start = somewhere(rng, 0.7);
            let ends = [start, start + somewhere(rng, 0.3)];
            if at < count {
                Round { ends, radii: std::array::from_fn(|_| range(rng, 0.0, 0.15)) }
            } else {
                STILL
            }
        })
    }

    /// What's left out for a probe is out of its reach at every turn its solve may come to, out to the edge of the rows and past
    /// it, so the depth by what's left is the depth by everybody, bit for bit.
    #[test]
    fn nobody_a_probe_can_come_to_is_left_out() {
        let mut rng = Pcg32::new(5, 1);
        let measures = &mut ClearanceMeasures::default();
        let (mut shapes, mut left_out, mut lay_in) = (Shapes::NOBODY, 0, 0);
        for round in 0..400 {
            let count = round % (MAX_OUTSIDE + 1);
            shapes.set(&some(&mut rng, count)[..count]);
            let all = Mask::MAX.checked_shr((MAX_OUTSIDE - count) as u32).unwrap_or(0);
            let held = Quat::from_scaled_axis(somewhere(&mut rng, 0.3));
            let turn = range(&mut rng, 0.0, 0.5);
            let mut probes: Vec<_> = (0..20)
                .map(|_| Probe {
                    fixed: somewhere(&mut rng, 0.5),
                    rotating: somewhere(&mut rng, 0.25),
                    radius: range(&mut rng, 0.0, 0.002),
                })
                .collect();
            let (whole, mut masks) = (probes.clone(), vec![3; 2]);
            shapes.cull(&mut probes, &mut masks, held, turn, measures, |_| true);
            assert_eq!((&probes, masks.len()), (&whole, whole.len()), "all are kept");
            for (probe, &mask) in probes.iter().zip(&masks) {
                left_out += (all & !mask).count_ones();
                for _ in 0..8 {
                    let axis = somewhere(&mut rng, 1.0).normalize_or(Vec3::Y);
                    let now = Quat::from_axis_angle(axis, range(&mut rng, 0.0, turn)) * held;
                    let point = probe.fixed + now * probe.rotating;
                    let by_all = shapes.depth(all, point, probe.radius, measures);
                    lay_in += u32::from(by_all > 0.0);
                    assert_eq!(by_all.to_bits(), shapes.depth(mask, point, probe.radius, measures).to_bits());
                }
            }
            shapes.cull(&mut probes, &mut masks, held, turn, measures, |_| false);
            assert!(masks.iter().all(|&mask| mask != 0) && masks.len() == probes.len());
        }
        assert!(left_out > 10_000 && lay_in > 1_000, "{left_out} left out, {lay_in} in");
    }

    /// A strand in one is turned out of it at once, by little more than it takes.
    #[test]
    fn the_way_out_is_straight_out() {
        let mut rng = Pcg32::new(9, 1);
        let measures = &mut ClearanceMeasures::default();
        let mut shapes = Shapes::NOBODY;
        let mut went = 0;
        for _ in 0..200 {
            // Across a strand that hangs down, a little beside it.
            let beside = range(&mut rng, -0.02, 0.02);
            let way = Vec3::new(det::cos(beside * 200.0), 0.0, det::sin(beside * 200.0));
            let middle = Vec3::new(0.0, range(&mut rng, -0.3, -0.2), 0.0) + way * range(&mut rng, 0.01, 0.05);
            let across = way.cross(Vec3::Y) * 0.2;
            shapes.set(&[Round { ends: [middle - across, middle + across], radii: [0.03, 0.05] }]);
            let probes: Vec<_> = (1..=12)
                .map(|at| Probe {
                    fixed: Vec3::ZERO,
                    rotating: Vec3::NEG_Y * 0.03 * at as f32,
                    radius: 0.002,
                })
                .collect();
            let mut masks = Vec::new();
            shapes.ask(&probes, &mut masks, Quat::IDENTITY, measures);
            let deep = shapes.deepest(&probes, Quat::IDENTITY, measures);
            let Some(out) = shapes.way_out(&probes, &masks, Quat::IDENTITY, measures) else {
                assert!(deep <= 0.0, "{deep} deep and no way out");
                continue;
            };
            went += 1;
            let left = shapes.deepest(&probes, out, measures);
            assert!(left < 0.3 * deep + 0.001, "{deep} deep, {left} after");
            assert!(out.angle_between(Quat::IDENTITY) < 2.0 * (deep + 0.001) / 0.2);
        }
        assert!(went > 100);
    }

    /// They're placed in the chest's space at its scale, and ahead by how each moved since it was last placed, by its key and not its
    /// place in the list, at most 7 cm. Nobody is ahead who has just come, after a gap, or in no time.
    #[test]
    fn they_go_on_ahead_as_they_moved() {
        let one =
            |key, x: f32| Outside { key, ends: [Vec3::X * x, Vec3::new(x, 1.0, 0.0)], radii: [0.1, 0.2] };
        let chest = Affine3A::from_scale(Vec3::splat(2.0));
        let mut around = Around::NOBODY;
        let starts = |shapes: &Shapes| -> Vec<f32> {
            // How far a point left of them all is from each.
            let point = Vec3::new(-10.0, 0.0, 0.0);
            let from = |shape: &Taper| {
                let (middle, radius) = shape.nearest(point);
                point.distance(middle) - radius
            };
            shapes.shapes[..shapes.count].iter().map(from).collect()
        };
        let mut place = |told: &[Outside], span: f32, gap: bool| {
            if gap {
                around.forget();
            }
            around.tell(told);
            around.place(chest, span);
            let (now, ahead) = (starts(&around.now), starts(&around.ahead));
            let goes: Vec<f32> = now.iter().zip(&ahead).map(|(now, ahead)| ahead - now).collect();
            (now, goes)
        };
        let is = |goes: &[f32], wanted: &[f32]| {
            goes.len() == wanted.len() && goes.iter().zip(wanted).all(|(a, b)| (a - b).abs() < 1e-3)
        };
        let (now, goes) = place(&[one(3, 0.0), one(5, 1.0)], 1.0, false);
        // Ten metres less its radius, and then a metre of the model's more, both at twice the size.
        assert!((now[0] - (10.0 - 0.2)).abs() < 0.06, "{now:?}");
        assert!((now[1] - now[0] - 2.0).abs() < 0.06 && is(&goes, &[0.0, 0.0]), "{now:?} {goes:?}");
        let (_, goes) = place(&[one(3, 0.01), one(4, 0.5), one(5, 1.3)], 2.0, false);
        assert!(is(&goes, &[0.02, 0.0, 0.07]), "{goes:?}");
        let (_, goes) = place(&[one(5, 1.31)], 0.0, false);
        assert!(is(&goes, &[0.0]), "in no time: {goes:?}");
        let (_, goes) = place(&[one(5, 1.31)], 1.0, false);
        assert!(is(&goes, &[0.04]), "from where it was last placed with time: {goes:?}");
        assert!(is(&place(&[one(5, 1.33)], 1.0, true).1, &[0.0]), "after a gap");
        assert!(place(&[], 1.0, false).0.is_empty());
        assert!(is(&place(&[one(5, 1.4)], 1.0, false).1, &[0.0]), "told of again");
    }
}
