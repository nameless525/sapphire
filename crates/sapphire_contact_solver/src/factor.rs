//! A symmetric matrix taken apart as `L D Lᵀ`, a row at a time, each stored from its first number that isn't zero.
//! A row can be taken out again, and what's left stays taken apart.
//!
//! Before a row is added its numbers are put down one by one: first any that it only keeps, then those for the lines it
//! has to do with, and its own.

use std::cmp::Ordering;

use crate::real::Real;

/// How many partial sums a dot product keeps: two registers of four, on every processor that this runs on.
const SUMS: usize = 8;

/// The sum of each `a` times its `b`, as far as both go. Each product goes to the next of eight sums, and those are added up
/// in the order below. That order is part of the answer: another gives other bits.
///
/// **The compiler puts this into lanes, and only as it's written.** The numbers must come in whole chunks of eight, of a
/// length that it knows. When the last, shorter one ran through the same loop, all of it was done one by one. No count
/// can tell, so look after any change here:
/// `CARGO_PROFILE_RELEASE_LTO=off cargo rustc -p sapphire_contact_solver --release --lib -- --emit asm`, and in
/// `target/release/deps/sapphire_contact_solver-*.s` the loop of `dot` has two `fmul.4s` and two `fadd.4s` (arm64), or
/// `mulps` and `addps` (x86-64, with `--target x86_64-unknown-linux-gnu`). Where time is measured,
/// `lanes::what_it_takes_by_the_clock` fails without them.
pub(crate) fn dot<R: Real>(a: &[R], b: &[R]) -> R {
    let both = a.len().min(b.len());
    let (a, b) = (&a[..both], &b[..both]);
    let mut sums = [R::ZERO; SUMS];
    let ((a, a_left), (b, b_left)) = (a.as_chunks::<SUMS>(), b.as_chunks::<SUMS>());
    for (a, b) in a.iter().zip(b) {
        for k in 0..SUMS {
            sums[k] = sums[k] + a[k] * b[k];
        }
    }
    for ((sum, &a), &b) in sums.iter_mut().zip(a_left).zip(b_left) {
        *sum = *sum + a * b;
    }
    let [a, b, c, d, e, f, g, h] = sums;
    ((a + e) + (c + g)) + ((b + f) + (d + h))
}

#[derive(Clone, Copy, Debug)]
struct Line<R> {
    /// The first of the lines that it has a number for.
    first: u32,
    /// Where that number is, and how many it only keeps are before that.
    start: u32,
    kept: u32,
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
    /// By line, while one is taken out: how much it meets of what comes back, and how that changes the numbers below.
    back: Vec<[R; 2]>,
    /// How many numbers were taken times another and off a third, since it was last set to none. Clearing keeps it.
    pub work: usize,
}

impl<R: Real> Factor<R> {
    pub fn with_room(lines: usize, numbers: usize) -> Self {
        Self {
            lines: Vec::with_capacity(lines),
            // A line puts down its own as well before it's added.
            numbers: Vec::with_capacity(numbers + 1),
            answer: Vec::with_capacity(lines),
            back: Vec::with_capacity(lines),
            work: 0,
        }
    }

    /// What [`Self::with_room`] allocates.
    pub const fn bytes(lines: usize, numbers: usize) -> usize {
        let line = size_of::<Line<R>>() + size_of::<R>() + size_of::<[R; 2]>();
        lines * line + (numbers + 1) * size_of::<R>()
    }

    pub fn clear(&mut self) {
        self.lines.clear();
        self.numbers.clear();
        self.answer.clear();
        self.back.clear();
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    /// Whether there's room for a line of so many numbers, besides its own.
    pub fn fits(&self, numbers: usize) -> bool {
        self.numbers.len() + numbers < self.numbers.capacity()
    }

    /// Puts down a number of the line that's to come.
    pub fn put(&mut self, number: R) {
        self.numbers.push(number);
    }

    /// What's put down for it so far.
    pub fn coming(&self) -> &[R] {
        let ends = self.lines.last().map_or(0, |line| line.start() + self.lines.len() - 1 - line.first());
        &self.numbers[ends..]
    }

    /// What `line` only keeps.
    pub fn kept(&self, line: usize) -> &[R] {
        let line = &self.lines[line];
        &self.numbers[line.start() - line.kept as usize..line.start()]
    }

    /// The first line that `line` has a number for, and those numbers, over the pivots.
    pub fn numbers(&self, line: usize) -> (usize, &[R]) {
        let (first, start) = (self.lines[line].first(), self.lines[line].start());
        (first, &self.numbers[start..start + line - first])
    }

    /// Adds the line that's put down, with numbers from line `first` on and its own, which is `softer` than was put. Its
    /// pivot is never less than that, which in exact arithmetic it can't be.
    pub fn add(&mut self, first: usize, value: R, softer: R) {
        let at = self.lines.len();
        let own = self.numbers.pop().unwrap_or(R::ZERO) + softer;
        let start = self.numbers.len() - (at - first);
        let kept = self.coming().len() - (at - first);
        let (done, line) = self.numbers.split_at_mut(start);
        for (k, before) in self.lines[first..].iter().enumerate() {
            // Both lines have numbers from here on, up to `before` itself.
            let shared = before.first().max(first);
            let theirs = &done[before.start() + shared - before.first()..][..first + k - shared];
            self.work += theirs.len();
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
            kept: kept as u32,
            inverse: R::ONE / pivot.max(softer),
            value,
        });
        self.answer.push(R::ZERO);
        self.back.push([R::ZERO; 2]);
    }

    /// Takes line `gone` out, as if it had never been added. What it took from those after it comes back to them, and
    /// that is one square more to take apart (Gill, Golub, Murray and Saunders 1974, their method C1). It only ever adds
    /// to a pivot.
    pub fn remove(&mut self, gone: usize) {
        let out = self.lines[gone];
        let (mut weight, mut value) = (R::ONE / out.inverse, out.value * out.inverse);
        let mut to = out.start() - out.kept as usize;
        for at in gone + 1..self.lines.len() {
            let mut line = self.lines[at];
            let (first, start) = (line.first(), line.start());
            let mut meets = R::ZERO;
            let kept = line.kept as usize;
            // Two for each of its numbers, at most.
            self.work += 2 * (at - first);
            self.numbers.copy_within(start - kept..start, to);
            to += kept;
            line.start = to as u32;
            for k in first..at {
                let mut number = self.numbers[start + k - first];
                match k.cmp(&gone) {
                    Ordering::Less => {}
                    Ordering::Equal => {
                        meets = number;
                        continue;
                    }
                    Ordering::Greater => {
                        let [theirs, by] = self.back[k];
                        meets = meets - theirs * number;
                        number = number + by * meets;
                    }
                }
                self.numbers[to] = number;
                to += 1;
            }
            line.first -= u32::from(first > gone);
            let more = weight * meets;
            let less = R::ONE / (R::ONE + more * meets * line.inverse);
            (line.value, value) = (line.value + more * value, value - meets * line.value * line.inverse);
            line.inverse = line.inverse * less;
            weight = weight * less;
            self.back[at] = [meets, more * line.inverse];
            self.lines[at - 1] = line;
        }
        self.numbers.truncate(to);
        self.lines.pop();
        self.answer.pop();
        self.back.pop();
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

    fn add(factor: &mut Factor<f32>, first: usize, numbers: &[f32], own: f32, value: f32, softer: f32) {
        // Two that it only keeps, and which nothing may touch.
        for &number in [value, own].iter().chain(numbers).chain([&own]) {
            factor.put(number);
        }
        factor.add(first, value, softer);
    }

    fn is_kept(factor: &Factor<f32>, line: usize, own: f32, value: f32) {
        assert_eq!(factor.kept(line), [value, own], "line {line}");
    }

    /// A line that begins late, and one whose first numbers the line before it lacks.
    #[test]
    fn a_system_with_gaps_is_solved() {
        let matrix =
            [[4.0, 1.0, 0.0, 0.5], [1.0, 5.0, 0.0, 0.0], [0.0, 0.0, 3.0, 1.0], [0.5, 0.0, 1.0, 6.0f32]];
        let (firsts, wanted) = ([0, 0, 2, 0], [1.0, -2.0, 0.5, 3.0f32]);
        let mut factor = Factor::with_room(4, 13);
        for (at, row) in matrix.iter().enumerate() {
            let value = dot(row, &wanted);
            add(&mut factor, firsts[at], &row[firsts[at]..at], row[at], value, 0.0);
        }
        factor.solve(0, 4, |_| 0.0);
        for (at, wanted) in wanted.into_iter().enumerate() {
            assert!((factor.answer(at) - wanted).abs() < 1e-6);
        }
    }

    /// With any line taken out it's the system of the others, to rounding, and so with a line added after.
    #[test]
    fn a_line_comes_out_again() {
        let matrix = [
            [4.0, 1.0, 0.0, 0.5, 0.0],
            [1.0, 5.0, 0.0, 0.0, 2.0],
            [0.0, 0.0, 3.0, 1.0, 0.0],
            [0.5, 0.0, 1.0, 6.0, -1.0],
            [0.0, 2.0, 0.0, -1.0, 7.0f32],
        ];
        let (firsts, right) = ([0, 0, 2, 0, 1], [1.0, -2.0, 0.5, 3.0, 0.25f32]);
        for gone in 0..4 {
            let mut factor = Factor::with_room(5, 20);
            for (at, row) in matrix.iter().enumerate().take(4) {
                add(&mut factor, firsts[at], &row[firsts[at]..at], row[at], right[at], 0.0);
            }
            factor.remove(gone);
            let mut left: Vec<usize> = (0..4).filter(|&at| at != gone).collect();
            let last: Vec<f32> = left.iter().map(|&at| matrix[4][at]).collect();
            add(&mut factor, 0, &last, 7.0, right[4], 0.0);
            left.push(4);
            for (line, &at) in left.iter().enumerate() {
                is_kept(&factor, line, matrix[at][at], right[at]);
            }
            factor.solve(0, 4, |_| 0.0);
            for &at in &left {
                let met: f32 =
                    left.iter().enumerate().map(|(k, &other)| matrix[at][other] * factor.answer(k)).sum();
                assert!((met - right[at]).abs() < 2e-6, "without {gone}, row {at}: {met}");
            }
        }
    }

    #[test]
    fn no_pivot_is_less_than_its_floor() {
        let mut factor = Factor::with_room(2, 7);
        add(&mut factor, 0, &[], 1.0, 1.0, 1e-6);
        add(&mut factor, 0, &[1.0], 0.5, 1.0, 1e-6);
        assert_eq!(factor.inverse(1), 1.0 / 1e-6);
    }
}
