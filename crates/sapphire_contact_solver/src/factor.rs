//! A symmetric matrix taken apart as `L D Lᵀ`, a row at a time, each stored from its first number that isn't zero.

use crate::real::Real;

/// How many partial sums a dot product keeps. Lanes keep the same eight, which is how they give the scalar path's bits.
const SUMS: usize = 8;

pub(crate) fn dot<R: Real>(a: &[R], b: &[R]) -> R {
    let mut sums = [R::ZERO; SUMS];
    for (a, b) in a.chunks(SUMS).zip(b.chunks(SUMS)) {
        for ((sum, &a), &b) in sums.iter_mut().zip(a).zip(b) {
            *sum = *sum + a * b;
        }
    }
    let [a, b, c, d, e, f, g, h] = sums;
    ((a + e) + (c + g)) + ((b + f) + (d + h))
}

#[derive(Clone, Copy, Debug)]
struct Line<R> {
    /// The first of the lines that it has a number for.
    first: u32,
    /// Where that number is.
    start: u32,
    /// One over the line's pivot.
    inverse: R,
    /// The right side, with what the lines before take of it.
    value: R,
}

impl<R> Line<R> {
    fn first(&self) -> usize {
        self.first as usize
    }

    fn start(&self) -> usize {
        self.start as usize
    }
}

/// The numbers and lines of a system, solved as they are added.
#[derive(Clone, Debug, Default)]
pub(crate) struct Factor<R> {
    lines: Vec<Line<R>>,
    numbers: Vec<R>,
    answer: Vec<R>,
}

impl<R: Real> Factor<R> {
    pub fn with_room(lines: usize, numbers: usize) -> Self {
        Self {
            lines: Vec::with_capacity(lines),
            numbers: Vec::with_capacity(numbers),
            answer: Vec::with_capacity(lines),
        }
    }

    pub fn clear(&mut self) {
        self.lines.clear();
        self.numbers.clear();
        self.answer.clear();
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    /// Adds a line whose numbers begin at line `first`: `entry` gives the one for each line before it. Its pivot is
    /// never less than `least`, which in exact arithmetic it can't be.
    pub fn add(&mut self, first: usize, entry: impl FnMut(usize) -> R, own: R, value: R, least: R) {
        let (at, start) = (self.lines.len(), self.numbers.len());
        self.numbers.extend((first..at).map(entry));
        let (done, line) = self.numbers.split_at_mut(start);
        for (k, before) in self.lines[first..].iter().enumerate() {
            // Both lines have numbers from here on, up to `before` itself.
            let shared = before.first().max(first);
            let theirs = &done[before.start() + shared - before.first()..][..first + k - shared];
            line[k] = line[k] - dot(&line[shared - first..k], theirs);
        }
        let (mut pivot, mut value) = (own, value);
        for (number, before) in line.iter_mut().zip(&self.lines[first..]) {
            let scaled = *number * before.inverse;
            pivot = pivot - *number * scaled;
            value = value - before.value * scaled;
            *number = scaled;
        }
        self.lines.push(Line {
            first: first as u32,
            start: start as u32,
            inverse: R::ONE / pivot.max(least),
            value,
        });
        self.answer.push(R::ZERO);
    }

    /// Takes the lines before `line` off `value`, as they were taken off its right side: `values` has theirs by line,
    /// from the line's first.
    pub fn reduce<T: Copy>(&self, line: usize, value: T, values: &[T], less: impl Fn(T, R, &T) -> T) -> T {
        let (first, start) = (self.lines[line].first(), self.lines[line].start());
        let numbers = &self.numbers[start..][..line - first];
        numbers.iter().zip(&values[first..line]).fold(value, |value, (&by, other)| less(value, by, other))
    }

    pub fn inverse(&self, line: usize) -> R {
        self.lines[line].inverse
    }

    pub fn value(&self, line: usize) -> R {
        self.lines[line].value
    }

    /// Solves for the lines from `first` to `end`, which nothing after them has numbers for. `off` is what else is to
    /// come off each line's right side.
    pub fn solve(&mut self, first: usize, end: usize, off: impl Fn(usize) -> R) {
        for line in first..end {
            self.answer[line] = (self.lines[line].value - off(line)) * self.lines[line].inverse;
        }
        for at in (first..end).rev() {
            let (line, known) = (self.lines[at], self.answer[at]);
            let numbers = &self.numbers[line.start()..][..at - line.first()];
            for (answer, &by) in self.answer[line.first()..at].iter_mut().zip(numbers) {
                *answer = *answer - by * known;
            }
        }
    }

    pub fn answer(&self, line: usize) -> R {
        self.answer[line]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A line that begins late, and one whose first numbers the line before it lacks.
    #[test]
    fn a_system_with_gaps_is_solved() {
        let matrix =
            [[4.0, 1.0, 0.0, 0.5], [1.0, 5.0, 0.0, 0.0], [0.0, 0.0, 3.0, 1.0], [0.5, 0.0, 1.0, 6.0f32]];
        let (firsts, wanted) = ([0, 0, 2, 0], [1.0, -2.0, 0.5, 3.0f32]);
        let mut factor = Factor::with_room(4, 4);
        for (at, row) in matrix.iter().enumerate() {
            let value = dot(row, &wanted);
            factor.add(firsts[at], |k| row[k], row[at], value, 0.0);
        }
        factor.solve(0, 4, |_| 0.0);
        for (at, wanted) in wanted.into_iter().enumerate() {
            assert!((factor.answer(at) - wanted).abs() < 1e-6);
        }
    }

    #[test]
    fn no_pivot_is_less_than_its_floor() {
        let mut factor = Factor::with_room(2, 1);
        factor.add(0, |_| 0.0, 1.0f32, 1.0, 1e-6);
        factor.add(0, |_| 1.0, 1.0, 1.0, 1e-6);
        assert_eq!(factor.inverse(1), 1.0 / 1e-6);
    }
}
