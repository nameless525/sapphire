//! The rows in force as one small symmetric matrix, and its solution: how hard each row pulls.
//!
//! An entry says how far a pull of 1 along one row moves another's number. It comes from the [spread](crate::spread)
//! where the two rows' paths part, so nothing here is as wide as a body has joints.
//!
//! **A planted leg is folded into its member.** The rows of goals that hold one leg and nothing else, as a foot's do, are
//! solved first, by themselves. The rest of the body feels them through the pelvis: they take from its spread, and hand
//! on a push. The matrix proper has only what's left, which is a group's hands, and that keeps a ring of six as cheap a
//! member as a pair. What else pulls at such a leg, as a limit does or a hand that lies on it, [keeps](Touch) what each
//! of the folded rows meets of it.
//!
//! **From round to round only what changes is worked out.** Which rows push is found by trying. A row that's let go comes
//! out of the matrix again, and one that's taken up goes in last. The folded rows are always in force.
//!
//! **It isn't taken apart member by member.** The rows go in by member already, each one's own before what joins two, so
//! all that could still be saved is a product with a zero. With clips playing that's 18 % of the operations for seven who
//! hold one, 6 to 9 % for a ring of six and 2 % for five who hold one, and there's none for one or two people. That isn't
//! worth a second form of it.
//!
//! **A goal that ramps in** has weight w, and where two of its own rows meet, the entry counts 1 / w times. It's as if
//! that goal's bodies gave that much more to it alone, so it closes about w of the way that it would at full weight,
//! straight and with its facing. One softness for all its rows couldn't: an arm that's nearly straight gives far more to
//! the side than along itself. What counts is the entry before any leg was folded. Behind a folded one the pelvis gives
//! less, and the second leg would come out other than the first.

use std::cmp::Ordering;
use std::ops::Range;

use crate::factor::{Factor, dot};
use crate::figure::{Eases, Figure, PATH, SEGMENTS, fork};
use crate::maths::{Motion, Vector, Wrench};
use crate::real::Real;
use crate::rows::{LEGS, MEMBERS, On, Part, Push, Rows, leg_of};
use crate::spread::{Spread, spread_below};

/// The six segments of the two legs, a bit each.
const LEG_SEGMENTS: [u32; LEGS] = [0b01_0101 << 13, 0b10_1010 << 13];

/// What a row does to one member at one end.
#[derive(Clone, Copy, Debug)]
enum Act<'a, R> {
    Pull(&'a Wrench<R>),
    Turn(&'a [Option<Part<R>>; 2]),
}

/// The ends of a row, and where each is.
fn acts<R: Real>(push: &Push<R>) -> [Option<(On, Act<'_, R>)>; 2] {
    match push {
        Push::Ends(ends) => {
            ends.each_ref().map(|end| end.as_ref().map(|end| (end.on, Act::Pull(&end.wrench))))
        }
        Push::Joints { on, parts, .. } => [Some((*on, Act::Turn(parts))), None],
    }
}

/// A leg whose goals are folded into its member.
#[derive(Clone, Copy, Debug, Default)]
struct Folded<R> {
    /// The lines that they are in.
    first: usize,
    end: usize,
    /// What a pull at the pelvis met before, and how far the legs before it move that.
    before: Spread<R>,
    moved: Motion<R>,
}

/// What is kept of a row's end that pulls at a leg with folded rows, or turns a joint of one.
#[derive(Clone, Copy, Debug)]
struct Touch<'a, R> {
    leg: usize,
    /// How much each folded row meets of it, from its leg's first line to the last of its member's.
    met: &'a [R],
    /// How it moves the pelvis, with its own leg's rows holding, and with the other's as well.
    own: Motion<R>,
    whole: Motion<R>,
}

/// How many numbers a [`Touch`] is besides what each row meets.
pub(crate) const TOUCH: usize = 12;

/// A pull of 1 along a row, and how each segment moves by it, worked out once a place.
struct Pull<'a, R> {
    acts: [Option<(On, Act<'a, R>)>; 2],
    /// By end, then by the joint where the way to the other segment parts.
    known: [u32; 2],
    motions: [[Motion<R>; SEGMENTS]; 2],
}

impl<'a, R: Real> Pull<'a, R> {
    fn new(push: &'a Push<R>) -> Self {
        Self { acts: acts(push), known: [0; 2], motions: [[Motion::default(); SEGMENTS]; 2] }
    }

    /// How far its end `k` moves the number of a row that does `act` at `on`, through the joints that both hang from.
    fn at(
        &mut self,
        k: usize,
        on: On,
        act: Act<'_, R>,
        spreads: &[[Spread<R>; SEGMENTS]],
        eases: &[Eases<R>],
    ) -> R {
        let Some((own, does)) = self.acts[k] else { return R::ZERO };
        let turns = &eases[on.member()].turns;
        let turned = |wrench: &Wrench<R>, segment: usize, parts: &[Option<Part<R>>; 2]| {
            let on_path = parts.iter().flatten().filter(|part| PATH[segment] >> part.segment() & 1 != 0);
            on_path.fold(R::ZERO, |sum, part| sum + wrench.dot(&part.spin) * turns[part.segment()])
        };
        match (does, act) {
            (Act::Pull(wrench), Act::Pull(other)) => {
                other.dot(&self.motion(k, wrench, own, on.segment(), spreads))
            }
            (Act::Pull(wrench), Act::Turn(parts)) => turned(wrench, own.segment(), parts),
            (Act::Turn(parts), Act::Pull(wrench)) => turned(wrench, on.segment(), parts),
            (Act::Turn(parts), Act::Turn(others)) => {
                let mut sum = R::ZERO;
                for part in parts.iter().flatten() {
                    for other in others.iter().flatten().filter(|other| other.segment() == part.segment()) {
                        sum = sum + part.slope.dot(other.slope) * turns[part.segment()];
                    }
                }
                sum
            }
        }
    }

    /// How its end `k`, a `wrench` at `own`, moves `segment` of the same member.
    fn motion(
        &mut self,
        k: usize,
        wrench: &Wrench<R>,
        own: On,
        segment: usize,
        spreads: &[[Spread<R>; SEGMENTS]],
    ) -> Motion<R> {
        let fork = fork(own.segment(), segment);
        if self.known[k] >> fork & 1 == 0 {
            self.known[k] |= 1 << fork;
            self.motions[k][fork] = spreads[own.member()][fork].answer(wrench);
        }
        self.motions[k][fork]
    }
}

/// What each row's number should change by.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Wanted<'a, R> {
    /// By row.
    Listed(&'a [R]),
    /// It's where the row's pull goes.
    InPulls,
}

impl<R: Real> Wanted<'_, R> {
    fn of(self, rows: &Rows<R>, row: usize) -> R {
        match self {
            Self::Listed(wanted) => wanted[row],
            Self::InPulls => rows.list[row].pull,
        }
    }
}

/// The matrix of a step. From one set of rows in force to the next only their difference is worked out.
#[derive(Clone, Debug, Default)]
pub(crate) struct Matrix<R> {
    /// A line has the numbers of its [touches](Touch) before its own.
    factor: Factor<R>,
    /// The row that each line is of: the folded ones first, and from line `rest` on the others, in the order they came in.
    rows: Vec<u16>,
    rest: usize,
    /// Whether it's of the step that's being worked out.
    begun: bool,
    /// How a folded row's pull moves the pelvis, less what the lines before it took. By line.
    through: Vec<Motion<R>>,
    /// What the others pull at each folded row, when their pulls are known. By line.
    pulled: Vec<R>,
    /// What a pull at each segment meets, by member: at a leg before its own rows were folded, and else with all folded.
    /// Between two matrices the rows' softness is worked out here.
    pub spreads: Vec<[Spread<R>; SEGMENTS]>,
    legs: [[Folded<R>; LEGS]; MEMBERS],
    /// How far the folded rows' own pulls move each pelvis.
    moved: [Motion<R>; MEMBERS],
}

impl<R: Real> Matrix<R> {
    pub fn with_room(members: usize, rows: usize, numbers: usize) -> Self {
        Self {
            factor: Factor::with_room(rows, numbers),
            rows: Vec::with_capacity(rows),
            through: Vec::with_capacity(rows),
            pulled: Vec::with_capacity(rows),
            spreads: Vec::with_capacity(members),
            ..Self::default()
        }
    }

    /// What [`Self::with_room`] allocates.
    pub const fn bytes(members: usize, rows: usize, numbers: usize) -> usize {
        Factor::<R>::bytes(rows, numbers)
            + rows * (size_of::<u16>() + size_of::<Motion<R>>() + size_of::<R>())
            + members * size_of::<[Spread<R>; SEGMENTS]>()
    }

    /// Makes ready for a solve of that many members.
    pub fn make_room(&mut self, members: usize) {
        self.factor.work = 0;
        self.spreads.clear();
        self.spreads.resize(members, [Spread::default(); SEGMENTS]);
    }

    /// How much taking it apart has cost this solve so far: see [`Room::work`](crate::Room::work).
    pub fn work(&self) -> usize {
        self.factor.work
    }

    /// Everybody stands elsewhere, or is as stiff as they weren't: nothing in it holds any more.
    pub fn forget(&mut self) {
        self.begun = false;
    }

    /// Solves for the pulls of the rows that are on, and writes them. The others get none. `wanted` is what each row's
    /// number should change by.
    pub fn solve(
        &mut self,
        figures: &[Figure<R>],
        eases: &[Eases<R>],
        rows: &mut Rows<R>,
        wanted: Wanted<'_, R>,
    ) {
        if !(self.begun && self.change(eases, rows, wanted)) {
            self.make(figures, eases, rows, wanted);
        }
        self.factor.solve(self.rest, self.factor.len(), |_| R::ZERO);
        self.write(rows);
    }

    /// Takes out the rows that aren't in force any more, and adds those that are now. False where there's no room for that
    /// without putting all in order again.
    fn change(&mut self, eases: &[Eases<R>], rows: &Rows<R>, wanted: Wanted<'_, R>) -> bool {
        for line in (self.rest..self.rows.len()).rev() {
            if !rows.list[usize::from(self.rows[line])].on {
                self.factor.remove(line);
                self.rows.remove(line);
            }
        }
        self.add_rest(eases, rows, wanted)
    }

    /// Makes it from nothing.
    fn make(&mut self, figures: &[Figure<R>], eases: &[Eases<R>], rows: &Rows<R>, wanted: Wanted<'_, R>) {
        self.begun = true;
        self.factor.clear();
        self.rows.clear();
        self.through.clear();
        self.moved = [Motion::default(); MEMBERS];
        for (m, figure) in figures.iter().enumerate() {
            self.spreads[m][0] = Spread::of_root(eases[m].root, eases[m].turns[0]);
            let carrying = rows.carrying[m];
            let mut unfolded = carrying;
            for (leg, segments) in LEG_SEGMENTS.into_iter().enumerate() {
                spread_below(figure, &eases[m], carrying & segments, &mut self.spreads[m]);
                if self.fold(m, leg, eases, rows, wanted) {
                    unfolded &= !segments;
                }
            }
            spread_below(figure, &eases[m], unfolded, &mut self.spreads[m]);
        }
        self.rest = self.factor.len();
        self.pulled.clear();
        self.pulled.resize(self.rest, R::ZERO);
        let fits = self.add_rest(eases, rows, wanted);
        debug_assert!(fits, "in this order the rows were made to fit");
    }

    /// Solves the rows of one leg's goals up to their pull on the pelvis, and takes that from what the rest meets there.
    /// False where it has none.
    fn fold(
        &mut self,
        member: usize,
        leg: usize,
        eases: &[Eases<R>],
        rows: &Rows<R>,
        wanted: Wanted<'_, R>,
    ) -> bool {
        let first = self.factor.len();
        let (before, moved) = (self.spreads[member][0], self.moved[member]);
        self.legs[member][leg] = Folded { first, end: first, before, moved };
        for row in rows.in_leg(member, leg).filter(|&row| rows.list[row].on) {
            let line = self.factor.len();
            let push = &rows.list[row].push;
            let mut pull = Pull::new(push);
            for other in (first..line).map(|line| usize::from(self.rows[line])).chain([row]) {
                let moved = self.meets(&mut pull, &rows.list[other].push, eases);
                let more = self.under_way(&mut pull, row, other, rows, eases);
                self.factor.put(moved + more);
            }
            let (mut through, mut value) = (Motion::default(), wanted.of(rows, row));
            for (_, act) in acts(push).into_iter().flatten() {
                if let Act::Pull(wrench) = act {
                    through = self.spreads[member][0].answer(wrench);
                    value = value - wrench.dot(&self.moved[member]);
                }
            }
            self.add(first, row, rows, value);
            let through =
                self.factor.reduce(line, through, &self.through, |motion, by, other| motion.plus(-by, other));
            self.through.push(through);
        }
        let end = self.factor.len();
        self.legs[member][leg].end = end;
        for line in first..end {
            let (through, inverse) = (self.through[line], self.factor.inverse(line));
            self.spreads[member][0].add(&through, -inverse);
            self.moved[member] = self.moved[member].plus(self.factor.value(line) * inverse, &through);
        }
        first < end
    }

    /// How far a pull moves the number of the row that pushes with `other`, by the spreads as they are.
    fn meets(&self, pull: &mut Pull<'_, R>, other: &Push<R>, eases: &[Eases<R>]) -> R {
        let mut sum = R::ZERO;
        for (on, act) in acts(other).into_iter().flatten() {
            for k in 0..2 {
                if pull.acts[k].is_some_and(|(own, _)| own.member() == on.member()) {
                    sum = sum + pull.at(k, on, act, &self.spreads, eases);
                }
            }
        }
        sum
    }

    /// Adds what is in force, isn't folded and isn't there yet. False where there's no room.
    fn add_rest(&mut self, eases: &[Eases<R>], rows: &Rows<R>, wanted: Wanted<'_, R>) -> bool {
        // The first line that touches each member: a row meets none before those of its own members.
        let mut touched = [usize::MAX; MEMBERS];
        for (line, &row) in self.rows.iter().enumerate().skip(self.rest) {
            rows.list[usize::from(row)].push.first_line(line, &mut touched);
        }
        let there = self.rows.len();
        for row in rows.rest().filter(|&row| rows.list[row].on) {
            if self.rows[self.rest..there].contains(&(row as u16)) {
                continue;
            }
            let line = self.factor.len();
            let push = &rows.list[row].push;
            let first = push.first_line(line, &mut touched);
            let touches = acts(push).into_iter().flatten().filter_map(|(on, _)| self.folded_lines(on));
            if !self.factor.fits(touches.map(|lines| lines.len() + TOUCH).sum::<usize>() + line - first) {
                return false;
            }
            let mut pull = Pull::new(push);
            let mut value = wanted.of(rows, row);
            for k in 0..2 {
                let Some((on, act)) = pull.acts[k] else { continue };
                if let Some(lines) = self.folded_lines(on) {
                    value = value - self.touch(&mut pull, k, lines, row, rows, eases);
                } else if let Act::Pull(wrench) = act {
                    value = value - wrench.dot(&self.moved[on.member()]);
                }
            }
            for other in first..=line {
                let entry = self.entry(&mut pull, other, row, rows, eases);
                self.factor.put(entry);
            }
            self.add(first, row, rows, value);
        }
        true
    }

    /// The lines of the folded rows that meet what's done at `on` other than through the pelvis: its own leg's, and those
    /// of the member's next. None where nothing of that leg is folded.
    fn folded_lines(&self, on: On) -> Option<Range<usize>> {
        let legs = &self.legs[on.member()];
        let own = &legs[usize::from(leg_of(on.segment())?)];
        (own.first < own.end).then(|| own.first..legs[LEGS - 1].end)
    }

    /// Puts down the [`Touch`] of a pull's end `k`, which these folded `lines` meet. Gives how far all that's folded moves
    /// that end's number by itself.
    fn touch(
        &mut self,
        pull: &mut Pull<'_, R>,
        k: usize,
        lines: Range<usize>,
        row: usize,
        rows: &Rows<R>,
        eases: &[Eases<R>],
    ) -> R {
        let Some((on, act)) = pull.acts[k] else { return R::ZERO };
        let own = self.legs[on.member()][usize::from(leg_of(on.segment()).unwrap_or(0))];
        let begins = self.factor.coming().len();
        let (mut whole, mut moved) = match act {
            Act::Pull(wrench) => (own.before.answer(wrench), wrench.dot(&own.moved)),
            Act::Turn(_) => (Motion::default(), R::ZERO),
        };
        let mut held = whole;
        for line in lines.clone() {
            if line == own.end {
                held = whole;
            }
            let other = usize::from(self.rows[line]);
            let mut met = R::ZERO;
            for (at, act) in acts(&rows.list[other].push).into_iter().flatten() {
                met = met
                    + match act {
                        Act::Pull(wrench) if line >= own.end => wrench.dot(&held),
                        _ => pull.at(k, at, act, &self.spreads, eases),
                    };
            }
            met = met + self.under_way(pull, row, other, rows, eases);
            let (first, numbers) = self.factor.numbers(line);
            met = met - dot(numbers, &self.factor.coming()[begins + first - lines.start..]);
            self.factor.put(met);
            let taken = met * self.factor.inverse(line);
            whole = whole.plus(-taken, &self.through[line]);
            moved = moved + taken * self.factor.value(line);
        }
        if own.end == lines.end {
            held = whole;
        }
        for motion in [held, whole] {
            motion.moves.0.into_iter().chain(motion.turns.0).for_each(|number| self.factor.put(number));
        }
        moved
    }

    /// The touches of a row that pushes with `push`, by its ends, out of the numbers `kept` of them.
    fn touches<'a>(&self, push: &Push<R>, mut kept: &'a [R]) -> [Option<Touch<'a, R>>; 2] {
        acts(push).map(|end| {
            let (on, _) = end?;
            let (met, after) = kept.split_at(self.folded_lines(on)?.len());
            let (motions, after) = after.split_at(TOUCH);
            kept = after;
            let motion = |at: usize| Motion {
                moves: Vector(std::array::from_fn(|k| motions[at + k])),
                turns: Vector(std::array::from_fn(|k| motions[at + 3 + k])),
            };
            let leg = usize::from(leg_of(on.segment())?);
            Some(Touch { leg, met, own: motion(0), whole: motion(6) })
        })
    }

    /// How far a pull along `row`, which goes in next, moves the number of the row at line `line`: one that isn't folded,
    /// or itself.
    fn entry(
        &self,
        pull: &mut Pull<'_, R>,
        line: usize,
        row: usize,
        rows: &Rows<R>,
        eases: &[Eases<R>],
    ) -> R {
        let next = line == self.rows.len();
        let other = if next { row } else { usize::from(self.rows[line]) };
        let push = &rows.list[other].push;
        let own = self.touches(&rows.list[row].push, self.factor.coming());
        let theirs = if next { own } else { self.touches(push, self.factor.kept(line)) };
        let mut sum = self.under_way(pull, row, other, rows, eases);
        for ((on, act), theirs) in acts(push).into_iter().zip(&theirs).filter_map(|(end, t)| Some((end?, t)))
        {
            for k in 0..2 {
                let Some((at, does)) = pull.acts[k].filter(|(at, _)| at.member() == on.member()) else {
                    continue;
                };
                let by = |act: Act<'_, R>, motion: &Motion<R>| match act {
                    Act::Pull(wrench) => wrench.dot(motion),
                    Act::Turn(_) => R::ZERO,
                };
                sum = sum
                    + match (&own[k], theirs) {
                        (None, None) => pull.at(k, on, act, &self.spreads, eases),
                        // What's outside a leg feels it by the pelvis.
                        (Some(own), None) => by(act, &own.whole),
                        (None, Some(theirs)) => by(does, &theirs.whole),
                        (Some(own), Some(theirs)) => {
                            let apart = match own.leg.cmp(&theirs.leg) {
                                Ordering::Equal => pull.at(k, on, act, &self.spreads, eases),
                                Ordering::Less => by(act, &own.own),
                                Ordering::Greater => by(does, &theirs.own),
                            };
                            let lines = self.legs[at.member()][own.leg.max(theirs.leg)].first
                                ..self.legs[at.member()][LEGS - 1].end;
                            let last = |met: &'_ [R]| met.len() - lines.len();
                            let both = own.met[last(own.met)..].iter().zip(&theirs.met[last(theirs.met)..]);
                            lines
                                .clone()
                                .zip(both)
                                .fold(apart, |sum, (line, (&a, &b))| sum - a * b * self.factor.inverse(line))
                        }
                    };
            }
        }
        sum
    }

    /// How much more than its [entry](Self::entry) a pull along `row` counts for `other`, where both are of one goal
    /// that's under way.
    fn under_way(
        &self,
        pull: &mut Pull<'_, R>,
        row: usize,
        other: usize,
        rows: &Rows<R>,
        eases: &[Eases<R>],
    ) -> R {
        let Some((_, times)) = rows.under_way(row).filter(|(own, _)| own.contains(&other)) else {
            return R::ZERO;
        };
        let mut sum = R::ZERO;
        for (on, act) in acts(&rows.list[other].push).into_iter().flatten() {
            for k in 0..2 {
                let (Some((own, Act::Pull(wrench))), Act::Pull(theirs)) = (pull.acts[k], act) else {
                    continue;
                };
                let member = own.member();
                if member != on.member() {
                    continue;
                }
                let mut motion = Spread::of_root(eases[member].root, eases[member].turns[0]).answer(wrench);
                let fork = fork(own.segment(), on.segment());
                if fork > 0 {
                    // What the joints below the pelvis add, whatever was folded when that was worked out.
                    let pelvis = match leg_of(fork).map(|leg| &self.legs[member][usize::from(leg)]) {
                        Some(leg) if leg.first < leg.end => leg.before.answer(wrench),
                        _ => self.spreads[member][0].answer(wrench),
                    };
                    let below = pull.motion(k, wrench, own, on.segment(), &self.spreads);
                    motion = motion.plus(R::ONE, &below).plus(-R::ONE, &pelvis);
                }
                sum = sum + theirs.dot(&motion);
            }
        }
        sum * (times - R::ONE)
    }

    /// How far the pulls of its own goal leave `row` open besides, where that's under way and `row` isn't in force.
    pub fn loose(&self, row: usize, rows: &Rows<R>, eases: &[Eases<R>]) -> R {
        let Some((own, _)) = rows.under_way(row) else { return R::ZERO };
        let mut pull = Pull::new(&rows.list[row].push);
        own.filter(|&other| rows.list[other].on).fold(R::ZERO, |sum, other| {
            sum + self.under_way(&mut pull, row, other, rows, eases) * rows.list[other].pull
        })
    }

    /// Adds the line of a row whose numbers are put down, beginning at line `first`.
    fn add(&mut self, first: usize, row: usize, rows: &Rows<R>, value: R) {
        self.factor.add(first, value, rows.list[row].softness);
        self.rows.push(row as u16);
    }

    /// Writes the pulls of the rows from line `rest` on, and works out those of the folded, last folded first.
    fn write(&mut self, rows: &mut Rows<R>) {
        for row in &mut rows.list {
            row.pull = R::ZERO;
        }
        // What pulls on each pelvis, and on each folded row by its own leg. What pulls at a folded leg pulls on the pelvis
        // only for the legs before that one.
        let mut pelvis = [Wrench::default(); MEMBERS];
        let mut by_leg = [[Wrench::default(); LEGS]; MEMBERS];
        self.pulled.fill(R::ZERO);
        for line in self.rest..self.factor.len() {
            let row = usize::from(self.rows[line]);
            let by = self.factor.answer(line);
            rows.list[row].pull = by;
            let push = &rows.list[row].push;
            let mut kept = self.factor.kept(line);
            for (on, act) in acts(push).into_iter().flatten() {
                if let Some(lines) = self.folded_lines(on) {
                    let (met, after) = kept.split_at(lines.len());
                    kept = &after[TOUCH..];
                    for (pulled, &met) in self.pulled[lines].iter_mut().zip(met) {
                        *pulled = *pulled + met * by;
                    }
                }
                if let Act::Pull(wrench) = act {
                    let leg = self.folded_lines(on).and_then(|_| leg_of(on.segment()));
                    let to = match leg {
                        Some(leg) => &mut by_leg[on.member()][usize::from(leg)],
                        None => &mut pelvis[on.member()],
                    };
                    *to = to.plus(by, wrench);
                }
            }
        }
        for ((legs, by_leg), mut pelvis) in self.legs.iter().zip(by_leg).zip(pelvis).take(self.spreads.len())
        {
            for (&Folded { first, end, .. }, by_leg) in legs.iter().zip(by_leg).rev() {
                let (through, pulled) = (&self.through, &self.pulled);
                self.factor.solve(first, end, |line| pelvis.dot(&through[line]) + pulled[line]);
                for line in first..end {
                    let row = &mut rows.list[usize::from(self.rows[line])];
                    row.pull = self.factor.answer(line);
                    for (_, act) in acts(&row.push).into_iter().flatten() {
                        if let Act::Pull(wrench) = act {
                            pelvis = pelvis.plus(row.pull, wrench);
                        }
                    }
                }
                pelvis = pelvis.plus(R::ONE, &by_leg);
            }
        }
    }
}
