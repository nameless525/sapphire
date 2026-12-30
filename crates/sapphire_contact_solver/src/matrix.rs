//! The rows in force as one small symmetric matrix, and its solution: how hard each row pulls.
//!
//! An entry says how far a pull of 1 along one row moves another's number. It comes from the [spread](crate::spread)
//! where the two rows' paths part, so nothing here is as wide as a body has joints.
//!
//! **A planted leg is folded into its member.** Rows that hold one leg and nothing else, as a foot's do, are solved
//! first, by themselves. All the rest of the body feels of them goes through the pelvis: they take from its spread, and
//! hand on a push. The matrix proper has only what's left, which is a group's hands, and that keeps a ring of six as
//! cheap a member as a pair. A leg that somebody holds, or that its owner's hand does, goes in with the rest.
//!
//! **A goal that ramps in** has weight w, and where two of its own rows meet, the entry counts 1 / w times. It's as if
//! that goal's bodies gave that much more to it alone, so it closes about w of the way that it would at full weight,
//! straight and with its facing. One softness for all its rows couldn't: an arm that's nearly straight gives far more to
//! the side than along itself. What counts is the entry before any leg was folded. Behind a folded one the pelvis gives
//! less, and the second leg would come out other than the first.

use crate::factor::Factor;
use crate::figure::{Eases, Figure, PATH, SEGMENTS, fork};
use crate::maths::{Motion, Wrench};
use crate::real::Real;
use crate::rows::{LEGS, MEMBERS, Push, Rows};
use crate::spread::{Spread, spread_below};

/// The six segments of the two legs, a bit each.
const LEG_SEGMENTS: [u32; LEGS] = [0b01_0101 << 13, 0b10_1010 << 13];

/// A pull of 1 along a row, and how each segment moves by it, worked out once a place.
struct Pull<'a, R> {
    push: &'a Push<R>,
    spreads: &'a [[Spread<R>; SEGMENTS]],
    eases: &'a [Eases<R>],
    /// By end, then by the joint where the way to the other segment parts.
    known: [u32; 2],
    motions: [[Motion<R>; SEGMENTS]; 2],
}

impl<'a, R: Real> Pull<'a, R> {
    fn new(push: &'a Push<R>, spreads: &'a [[Spread<R>; SEGMENTS]], eases: &'a [Eases<R>]) -> Self {
        Self { push, spreads, eases, known: [0; 2], motions: [[Motion::default(); SEGMENTS]; 2] }
    }

    /// What it does to a `wrench` at `segment` of `member`: how far that gives.
    fn at(&mut self, member: usize, segment: usize, wrench: &Wrench<R>) -> R {
        let mut sum = R::ZERO;
        match self.push {
            Push::Ends(ends) => {
                for (k, end) in ends.iter().enumerate() {
                    let Some(end) = end.as_ref().filter(|end| end.on.member() == member) else { continue };
                    let fork = fork(end.on.segment(), segment);
                    if self.known[k] >> fork & 1 == 0 {
                        self.known[k] |= 1 << fork;
                        self.motions[k][fork] = self.spreads[member][fork].answer(&end.wrench);
                    }
                    sum = sum + wrench.dot(&self.motions[k][fork]);
                }
            }
            Push::Joints { on, parts, .. } if on.member() == member => {
                for part in parts.iter().flatten().filter(|part| PATH[segment] >> part.segment() & 1 != 0) {
                    sum = sum + wrench.dot(&part.spin) * self.eases[member].turns[part.segment()];
                }
            }
            Push::Joints { .. } => {}
        }
        sum
    }

    /// How far it moves the number of the row that `other` is of.
    fn on(&mut self, other: &Push<R>) -> R {
        match (self.push, other) {
            (_, Push::Ends(ends)) => ends
                .iter()
                .flatten()
                .fold(R::ZERO, |sum, end| sum + self.at(end.on.member(), end.on.segment(), &end.wrench)),
            // The same number either way round.
            (Push::Ends(_), Push::Joints { .. }) => Pull::new(other, self.spreads, self.eases).on(self.push),
            (Push::Joints { on, parts, .. }, Push::Joints { on: other, parts: others, .. }) => {
                let mut sum = R::ZERO;
                if on.member() == other.member() {
                    for part in parts.iter().flatten() {
                        for other in others.iter().flatten().filter(|other| other.segment() == part.segment())
                        {
                            let ease = self.eases[on.member()].turns[part.segment()];
                            sum = sum + part.slope.dot(other.slope) * ease;
                        }
                    }
                }
                sum
            }
        }
    }
}

/// What folding legs took from how a pull moves the members that its ends are on.
struct Away<R>([Option<(usize, Motion<R>)>; 2]);

impl<R: Real> Away<R> {
    /// How far that would have moved the number of the row that `other` is of.
    fn on(&self, other: &Push<R>) -> R {
        let Push::Ends(ends) = other else { return R::ZERO };
        let mut sum = R::ZERO;
        for end in ends.iter().flatten() {
            for (_, moves) in self.0.iter().flatten().filter(|(member, _)| *member == end.on.member()) {
                sum = sum + end.wrench.dot(moves);
            }
        }
        sum
    }
}

/// What a folded leg's rows do to the rest of the body: the lines they are in.
#[derive(Clone, Copy, Debug, Default)]
struct Folded {
    first: usize,
    end: usize,
}

/// The matrix of a solve, made anew for each set of rows in force.
#[derive(Clone, Debug, Default)]
pub(crate) struct Matrix<R> {
    factor: Factor<R>,
    /// The row that each line is of.
    rows: Vec<u16>,
    /// How a folded row's pull moves the pelvis, less what the lines before it took. By line, for the legs' lines.
    through: Vec<Motion<R>>,
    /// What a pull at each segment meets, by member: with the legs before it folded, while a matrix is made. Between two
    /// matrices the rows' softness is worked out here.
    pub spreads: Vec<[Spread<R>; SEGMENTS]>,
    legs: [[Folded; LEGS]; MEMBERS],
}

impl<R: Real> Matrix<R> {
    pub fn with_room(members: usize, rows: usize, numbers: usize) -> Self {
        Self {
            factor: Factor::with_room(rows, numbers),
            rows: Vec::with_capacity(rows),
            through: Vec::with_capacity(rows),
            spreads: Vec::with_capacity(members),
            legs: [[Folded::default(); LEGS]; MEMBERS],
        }
    }

    /// Makes ready for that many members.
    pub fn make_room(&mut self, members: usize) {
        self.spreads.clear();
        self.spreads.resize(members, [Spread::default(); SEGMENTS]);
    }

    /// Solves for the pulls of the rows that are on, and writes them. The others get none. `wanted` is what each row's
    /// number should change by, by row.
    pub fn solve(&mut self, figures: &[Figure<R>], eases: &[Eases<R>], rows: &mut Rows<R>, wanted: &[R]) {
        self.factor.clear();
        self.rows.clear();
        self.through.clear();
        // How far the folded legs' own pulls move each pelvis.
        let mut moved = [Motion::default(); MEMBERS];
        for (m, figure) in figures.iter().enumerate() {
            self.spreads[m][0] = Spread::of_root(eases[m].root, eases[m].turns[0]);
            let carrying = rows.carrying[m];
            let mut unfolded = carrying;
            for (leg, segments) in LEG_SEGMENTS.into_iter().enumerate() {
                spread_below(figure, &eases[m], carrying & segments, &mut self.spreads[m]);
                if self.fold(m, leg, eases, rows, wanted, &mut moved[m]) {
                    unfolded &= !segments;
                }
            }
            spread_below(figure, &eases[m], unfolded, &mut self.spreads[m]);
        }
        let first = self.factor.len();
        self.add_rest(eases, rows, wanted, &moved);
        self.factor.solve(first, self.factor.len(), |_| R::ZERO);
        self.write(first, rows);
    }

    /// Solves one leg's rows up to their pull on the pelvis, and takes that from what the rest meets there. False where
    /// it has none.
    fn fold(
        &mut self,
        member: usize,
        leg: usize,
        eases: &[Eases<R>],
        rows: &Rows<R>,
        wanted: &[R],
        moved: &mut Motion<R>,
    ) -> bool {
        let first = self.factor.len();
        for row in rows.in_leg(member, leg).filter(|&row| rows.list[row].on) {
            let line = self.factor.len();
            let push = &rows.list[row].push;
            // A leg's limit turns its own joints and leaves the pelvis where it is.
            let (mut through, mut value) = (Motion::default(), wanted[row]);
            if let Push::Ends(ends) = push {
                for end in ends.iter().flatten() {
                    through = self.spreads[member][0].answer(&end.wrench);
                    value = value - end.wrench.dot(moved);
                }
            }
            self.add(first, row, eases, rows, value);
            let through =
                self.factor.reduce(line, through, &self.through, |motion, by, other| motion.plus(-by, other));
            self.through.push(through);
        }
        self.legs[member][leg] = Folded { first, end: self.factor.len() };
        for line in first..self.factor.len() {
            let (through, inverse) = (self.through[line], self.factor.inverse(line));
            self.spreads[member][0].add(&through, -inverse);
            *moved = moved.plus(self.factor.value(line) * inverse, &through);
        }
        first < self.factor.len()
    }

    /// Adds what isn't folded.
    fn add_rest(&mut self, eases: &[Eases<R>], rows: &Rows<R>, wanted: &[R], moved: &[Motion<R>; MEMBERS]) {
        // The first line that touches each member: a row meets none before those of its own members.
        let mut touched = [usize::MAX; MEMBERS];
        for row in rows.rest().filter(|&row| rows.list[row].on) {
            let push = &rows.list[row].push;
            let mut value = wanted[row];
            if let Push::Ends(ends) = push {
                for end in ends.iter().flatten() {
                    value = value - end.wrench.dot(&moved[end.on.member()]);
                }
            }
            self.add(push.first_line(self.factor.len(), &mut touched), row, eases, rows, value);
        }
    }

    /// How much farther a pull of 1 along `push` would move its members if none of their legs were folded.
    fn folded_away(&self, push: &Push<R>, eases: &[Eases<R>]) -> Away<R> {
        let Push::Ends(ends) = push else { return Away([None; 2]) };
        Away(ends.map(|end| {
            let end = end?;
            let member = end.on.member();
            // A fold takes from the pelvis's spread, and as much from everything that hangs on it.
            let whole = Spread::of_root(eases[member].root, eases[member].turns[0]).answer(&end.wrench);
            Some((member, whole.plus(-R::ONE, &self.spreads[member][0].answer(&end.wrench))))
        }))
    }

    /// Adds a row's line, which begins at line `first`.
    fn add(&mut self, first: usize, row: usize, eases: &[Eases<R>], rows: &Rows<R>, value: R) {
        let (list, lines) = (&rows.list, &self.rows);
        let added = &list[row];
        let mut pull = Pull::new(&added.push, &self.spreads, eases);
        let under_way =
            rows.under_way(row).map(|(own, times)| (own, times, self.folded_away(&added.push, eases)));
        let mut entry = |other: usize| {
            let moved = pull.on(&list[other].push);
            match &under_way {
                Some((own, times, away)) if own.contains(&other) => {
                    moved + (*times - R::ONE) * (moved + away.on(&list[other].push))
                }
                _ => moved,
            }
        };
        let own = entry(row) + added.softness;
        self.factor.add(first, |line| entry(usize::from(lines[line])), own, value, added.softness);
        self.rows.push(row as u16);
    }

    /// Writes the pulls of the rows from line `rest` on, and works out those of the legs, last folded first.
    fn write(&mut self, rest: usize, rows: &mut Rows<R>) {
        for row in &mut rows.list {
            row.pull = R::ZERO;
        }
        // What pulls on each pelvis, besides the leg that's next.
        let mut pulled = [Wrench::default(); MEMBERS];
        let mut put =
            |factor: &Factor<R>, lines: std::ops::Range<usize>, pulled: &mut [Wrench<R>; MEMBERS]| {
                for line in lines {
                    let row = &mut rows.list[usize::from(self.rows[line])];
                    row.pull = factor.answer(line);
                    if let Push::Ends(ends) = &row.push {
                        for end in ends.iter().flatten() {
                            let pulled = &mut pulled[end.on.member()];
                            *pulled = pulled.plus(row.pull, &end.wrench);
                        }
                    }
                }
            };
        put(&self.factor, rest..self.factor.len(), &mut pulled);
        for m in 0..self.spreads.len() {
            for Folded { first, end } in self.legs[m].into_iter().rev() {
                let (through, wrench) = (&self.through, pulled[m]);
                self.factor.solve(first, end, |line| wrench.dot(&through[line]));
                put(&self.factor, first..end, &mut pulled);
            }
        }
    }
}
