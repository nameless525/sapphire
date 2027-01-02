//! The iteration: list the rows, solve them all at once, step, and again, until the pose stands still.

mod held;

use sapphire_body::Frame;
use sapphire_contact::{ContactFlags, ContactKind};
use sapphire_math::Vec3;

use crate::arms::reach;
use crate::curvature::stiffened;
use crate::figure::{Eases, Figure, Moves, Pose, SEGMENTS};
use crate::joins::{has_capsule, joined_by_a_joint};
use crate::limits::Limits;
use crate::maths::{Motion, Vector};
use crate::matrix::{Matrix, Wanted};
use crate::obstacles;
use crate::pace::{Began, HARDLY};
use crate::pairs::Pairs;
use crate::parts::Parts;
use crate::problem::{Member, Problem, Site, Solid};
use crate::real::Real;
use crate::report::{Room, Unsolved};
use crate::rows::{MEMBERS, Row, Rows};
use crate::start::Start;
use crate::straight::unlock;
use crate::sweeps::{motions, pulled};
use crate::swing::Swings;
use crate::tuning::{
    FARTHEST, LET_GO, MAY_PASS, MOST_CROSSINGS, OFF_SQUARE, OFF_UNIT, RELAXATION, ROUNDS_A_MEMBER,
    ROUNDS_A_STEP, ROUNDS_WITHOUT_GAIN, SETTLED_ARM, SETTLED_STEP, SETTLED_WAY, SPARE_ROUNDS, STEP_ABSURD,
    STEP_MOVE, STEP_TURN, TAKE_UP, TOUCHING, WORST_FIRST,
};

/// How a solve ended.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Ended {
    pub iterations: u8,
    pub settled: bool,
    /// Who is of a part that gave up, a bit each.
    pub gave_up: u8,
    /// Who has gone as far as they may, or as somebody of their part may.
    pub held_back: u8,
    /// Who has a free arm that's held back and isn't there yet.
    pub swings: u8,
    /// Who is of a part that took a step which still took something through something else.
    pub crossing: u8,
    pub left_out: usize,
}

/// What was taken of a step.
struct Taken<R> {
    /// How much of it each member took. Of one that was taken [in order](held), of what goes last.
    shares: [R; MEMBERS],
    /// Who has gone as far as they may, or as somebody of their part may, a bit each.
    held_back: u8,
}

/// Everything a solve works on, in the number `R`.
#[derive(Clone, Debug)]
pub(crate) struct Work<R> {
    room: Room,
    pub figures: Vec<Figure<R>>,
    pub limits: Vec<Limits<R>>,
    pub rows: Rows<R>,
    pub pairs: Pairs<R>,
    /// This iteration's eases, stiffened.
    eases: Vec<Eases<R>>,
    matrix: Matrix<R>,
    /// How far the joints go back toward the target if nothing pulls.
    back: Vec<Moves<R>>,
    /// What each row's number should change by, besides what [`Self::back`] does.
    wanted: Vec<R>,
    /// The rows whose being in force or not is wrong. While a step is taken [in order](held), those it puts in force.
    wrong: Vec<u16>,
    /// How many rounds the rest of the solve may take to put them right.
    spare: usize,
    /// How much work the whole solve may do: [`Room::work`].
    work: usize,
    /// What to move by, and each member's last step with how much of it was taken: none where there's none to go by.
    step: Vec<Moves<R>>,
    last: Vec<Option<(Moves<R>, R)>>,
    /// Who keeps the eases in [`Self::eases`] for the next step, a bit each: those who go on from an earlier solve have what
    /// they had at its end. Nobody once this one has taken a step.
    going_on: u8,
    /// The poses that a step went from, to take it back, and how deep anybody was in anybody there.
    before: Vec<Pose<R>>,
    deepest: R,
    /// Solves as if there were no [`Swings`], for a test to tell what they do, and those that the last solve began with.
    #[cfg(test)]
    pub lets_arms_jump: bool,
    #[cfg(test)]
    pub swings: [Swings<R>; MEMBERS],
    /// How far anything of each may be in the end from where it began, if there's a bound.
    pace: [Option<R>; MEMBERS],
}

impl<R: Real> Work<R> {
    pub fn new(room: Room) -> Self {
        let Room { members, rows, numbers, .. } = room;
        Self {
            room,
            figures: Vec::with_capacity(members),
            limits: Vec::with_capacity(members),
            rows: Rows::with_room(room),
            pairs: Pairs::with_room(room),
            eases: Vec::with_capacity(members),
            matrix: Matrix::with_room(members, rows, numbers),
            back: Vec::with_capacity(members),
            wanted: Vec::with_capacity(rows),
            wrong: Vec::with_capacity(rows),
            spare: 0,
            work: 0,
            step: Vec::with_capacity(members),
            last: Vec::with_capacity(members),
            going_on: 0,
            before: Vec::with_capacity(members),
            deepest: R::ZERO,
            pace: [None; MEMBERS],
            #[cfg(test)]
            lets_arms_jump: false,
            #[cfg(test)]
            swings: [Swings::default(); MEMBERS],
        }
    }

    /// What [`Self::new`] allocates.
    pub const fn bytes(room: Room) -> usize {
        let member = size_of::<Figure<R>>()
            + size_of::<Limits<R>>()
            + size_of::<Eases<R>>()
            + 2 * size_of::<Moves<R>>()
            + size_of::<Option<(Moves<R>, R)>>()
            + size_of::<Pose<R>>();
        let own = room.members * member + room.rows * (size_of::<R>() + size_of::<u16>());
        let matrix = Matrix::<R>::bytes(room.members, room.rows, room.numbers);
        own + Rows::<R>::bytes(room) + Pairs::<R>::bytes(room) + matrix
    }

    /// Takes a problem in, with everybody where their start has them, or as their target does. Gives the arms of each that may
    /// not go round their body at the pace of the rest.
    fn take(&mut self, problem: &Problem<'_>) -> Result<[Swings<R>; MEMBERS], Unsolved> {
        let Problem { members, goals, .. } = *problem;
        if members.len() > self.room.members.min(MEMBERS)
            || goals.len() > self.room.goals.min(usize::from(u16::MAX))
            || problem.obstacles.len() > self.room.obstacles.min(obstacles::MOST)
        {
            return Err(Unsolved::NoRoom);
        }
        check(problem)?;
        self.figures.clear();
        self.limits.clear();
        for member in members {
            let target: &[Frame; SEGMENTS] = member.target.try_into().map_err(|_| Unsolved::Mismatched)?;
            let figure = Figure::new(member, target);
            if member.start.is_some_and(|start| !start.fits(&figure)) {
                return Err(Unsolved::Mismatched);
            }
            self.limits.push(Limits::new(member.body, target, &figure));
            self.figures.push(figure);
        }
        reach(&mut self.figures, goals);
        self.rows.take(goals, &self.figures)?;
        self.pairs.take(problem, &self.figures);
        let count = members.len();
        self.matrix.make_room(count);
        self.eases.clear();
        self.eases.extend(self.figures.iter().map(|figure| figure.eases));
        for moves in [&mut self.back, &mut self.step] {
            moves.clear();
            moves.resize(count, Moves::default());
        }
        self.spare =
            SPARE_ROUNDS + ROUNDS_A_STEP * usize::from(problem.iterations) + ROUNDS_A_MEMBER * members.len();
        self.work = self.room.work.saturating_mul(usize::from(problem.iterations.div_ceil(8)));
        self.pace = std::array::from_fn(|m| members.get(m)?.pace.map(R::of));
        self.go_on(members);
        let mut swings = [Swings::default(); MEMBERS];
        for (m, swings) in swings.iter_mut().enumerate().take(count).filter(|&(m, _)| self.goes_on(m)) {
            #[cfg(test)]
            if self.lets_arms_jump {
                continue;
            }
            let drawn = members[m].drawn.filter(|drawn| check_target(drawn).is_ok());
            if let (Some(Ok(drawn)), Some(_)) = (drawn.map(TryInto::try_into), self.pace[m]) {
                let pushed = self.rows.pushed().map(|(pair, ..)| pair);
                *swings = Swings::of(m, pushed, goals, &self.figures[m], drawn);
            }
        }
        #[cfg(test)]
        self.swings.clone_from(&swings);
        Ok(swings)
    }

    /// Whether member `m` goes on from an earlier solve and hasn't taken a step yet.
    fn goes_on(&self, m: usize) -> bool {
        self.going_on >> m & 1 != 0
    }

    /// Puts everybody who has a [`Start`] where it has them.
    fn go_on(&mut self, members: &[Member<'_>]) {
        self.last.clear();
        self.going_on = 0;
        // By their seats in the solve that the starts are from. Of two who say the same, one is from another.
        let mut now = [None; MEMBERS];
        for (m, member) in members.iter().enumerate() {
            self.last.push(member.start.and_then(Start::last));
            if let Some(start) = member.start {
                start.lay_on(&mut self.figures[m]);
                self.eases[m] = self.figures[m].eases.shared(&start.eases());
                self.going_on |= 1 << m;
                now[start.seat()].get_or_insert(m);
            }
        }
        let starts = || members.iter().enumerate().filter_map(|(m, member)| Some((m, member.start?)));
        let pairs = &self.pairs;
        self.rows.go_on(
            starts().map(|(m, start)| (m, start.pressed())),
            starts().flat_map(|(m, start)| start.pushed(m, &now, pairs)),
        );
    }

    /// Solves `problem` and leaves the answer in [`Self::figures`] and [`Self::rows`].
    pub fn solve(&mut self, problem: &Problem<'_>) -> Result<Ended, Unsolved> {
        // Of a problem that's refused midway nobody should go on.
        let swings = self.take(problem).inspect_err(|_| self.figures.clear())?;
        Ok(self.run(problem.iterations, swings))
    }

    /// Solves the problem that was taken in, with the arms that [`Self::take`] gave.
    fn run(&mut self, iterations: u8, mut swings: [Swings<R>; MEMBERS]) -> Ended {
        let mut ended = self.take_steps(iterations, &mut swings);
        if ended.held_back != 0 {
            // No step asks for that while somebody is held back, as none settles then.
            ended.swings = self.swinging(&swings);
        }
        ended
    }

    /// As many steps as it takes, `iterations` at most.
    fn take_steps(&mut self, iterations: u8, swings: &mut [Swings<R>; MEMBERS]) -> Ended {
        let began = std::array::from_fn(|m| self.figures.get(m).map(Began::of).unwrap_or_default());
        if iterations > 0 {
            unlock(&mut self.figures, &self.limits, &self.rows.aims, &self.pace);
        }
        self.pairs.set_out(&self.figures);
        let mut ended = Ended::default();
        let mut stands = false;
        // How long each member's last step was before any of it was taken.
        let mut went = [R::of(STEP_ABSURD); MEMBERS];
        loop {
            let left_out = self.list();
            if ended.iterations == 0 {
                if self.going_on == 0 && self.rows.of_goals() == 0 && self.rows.met() {
                    // Nothing is asked, the target is within its own limits and nobody is in anybody's way.
                    ended.settled = true;
                    return ended;
                }
                if self.going_on == 0 {
                    self.press_touched();
                }
            } else {
                if ended.held_back == 0 {
                    ended.swings = self.swinging(swings);
                    ended.settled = ended.swings == 0 && stands && self.rows.met();
                }
                if stands && (ended.held_back | ended.swings) != 0 {
                    return ended;
                }
            }
            if ended.settled || ended.gave_up != 0 || ended.iterations == iterations || self.has_spent_all() {
                return ended;
            }
            self.deepest = self.pairs.deepest;
            let is_final = ended.iterations + 1 == iterations;
            let Some(still) = self.go(left_out, is_final, &began, swings, &mut ended, &mut went) else {
                return ended;
            };
            stands = still;
            ended.iterations += 1;
        }
    }

    /// Where member `m` goes on from.
    pub fn start(&self, m: usize) -> Start {
        Start::of(m, &self.figures[m], &self.rows, &self.pairs, self.last[m].as_ref())
    }

    /// Lists every row as everybody stands. Gives how many there was no room for.
    fn list(&mut self) -> usize {
        self.rows.write(&self.figures, &mut self.limits, &mut self.pairs, &mut self.matrix.spreads)
    }

    /// Solves the rows and takes the step: gives whether all [stand still](stands_still) after it. None where it's no step:
    /// a number that isn't one is none either, and the pose stays the last one that was a pose.
    ///
    /// What the step would take through each other gets a row, and the same step is solved again with those. `lengths` has how
    /// long each member's last step was, and gets this one's. `is_final` says that no step may follow.
    fn go(
        &mut self,
        mut left_out: usize,
        is_final: bool,
        began: &[Began<R>; MEMBERS],
        swings: &mut [Swings<R>; MEMBERS],
        ended: &mut Ended,
        lengths: &mut [R; MEMBERS],
    ) -> Option<bool> {
        self.before.clear();
        self.before.extend(self.figures.iter().map(Figure::pose));
        // Who comes from their clip, a bit each. How stiff what pulls at them makes them is known after this step.
        let new = if ended.iterations == 0 { !self.going_on } else { 0 };
        self.set_out(began, swings);
        let mut tries = MOST_CROSSINGS;
        let (parts, taken, own) = loop {
            ended.gave_up = self.press();
            ended.left_out = ended.left_out.max(left_out + self.rows.waiting());
            let own = self.lengths(R::of(SETTLED_ARM));
            let parts = Parts::of(&self.rows.list);
            let mut shares = self.relaxation(&parts);
            if is_final {
                self.stop_short(&parts, &mut shares);
            }
            let taken = self.take_step(&parts, shares, began);
            // The larger of a number and what isn't one may be the number, so no length tells that every part of a step is.
            // The pose does, and nothing has looked at it yet.
            if own.iter().any(|&own| own >= R::of(STEP_ABSURD))
                || !self.figures.iter().all(Figure::is_somewhere)
            {
                self.go_back();
                self.rows.list.iter_mut().for_each(|row| row.pull = R::ZERO);
                ended.gave_up = !0 >> (MEMBERS - self.figures.len());
                return None;
            }
            self.pairs.follow(&self.figures);
            // Where all of them have their rows already, they go round each other.
            if !self.pairs.find_crossed(&self.figures, |pair, place| self.rows.has(pair, place)) {
                break (parts, taken, own);
            }
            if ended.gave_up != 0 || tries == 0 || self.has_spent_all() {
                let crossed = parts.with(self.pairs.who_crossed());
                ended.crossing |= crossed;
                if tries > 0 {
                    // Of a step that was cut short the less deep pose is given, as after any that ends a solve.
                    ended.gave_up |= crossed;
                }
                break (parts, taken, own);
            }
            tries -= 1;
            self.go_back();
            let crossed =
                self.rows.add_crossed(&self.figures, &self.eases, &self.pairs, &mut self.matrix.spreads);
            left_out += crossed.left_out;
            if crossed.moved_up {
                // The rows have other places now, and all that's known goes by those.
                self.matrix.forget();
                self.wanted.clear();
            }
            // Nothing had pulled at whoever is new. Now it's known how stiff that makes them and their part, and it's as good
            // as a step more. The other parts stay as they are: those that took nothing through anything, and those where all
            // go on.
            let parts = Parts::of(&self.rows.list);
            let again = parts.with(crossed.members) & parts.with(new);
            if again == 0 {
                self.want();
            } else {
                self.going_on = !again;
                self.set_out(began, swings);
            }
        };
        self.pairs.arrive();
        // One that was cut short is kept too: two of them to and fro would never be damped otherwise.
        for ((last, step), taken) in self.last.iter_mut().zip(&self.step).zip(taken.shares) {
            // Whoever may go no farther has their last step still.
            if taken > R::ZERO {
                *last = Some((*step, taken));
            }
        }
        ended.held_back = taken.held_back;
        self.rows.keep_pulls();
        // As those went before who are of one part now.
        let (went, before) = (parts.most(&own), parts.most(lengths));
        *lengths = own;
        // A step that goes past the bound may have been too long. The next one tells, from where this one ends.
        let may_go = |m: usize| taken.held_back >> m & 1 == 0 || taken.shares[m] >= R::of(HARDLY);
        let is_done = |m: usize| !may_go(m) || stands_still(taken.shares[m], went[m], before[m]);
        Some((0..self.figures.len()).all(is_done))
    }

    /// Whether the solve has done all the work it may.
    fn has_spent_all(&self) -> bool {
        self.matrix.work() >= self.work
    }

    /// Everybody back to where the step began.
    fn go_back(&mut self) {
        for (figure, pose) in self.figures.iter_mut().zip(&self.before) {
            figure.go_back(pose);
        }
    }

    /// Whether the solve that `ended` gave up in a step which leaves somebody deeper in somebody than they were.
    pub fn ended_deeper(&self, ended: &Ended) -> bool {
        ended.gave_up != 0 && self.pairs.deepest > self.deepest
    }

    /// Those of `members`, a bit each, back to where the last step began, with the rows as they are there. A second time takes
    /// the step again.
    pub fn swap_back(&mut self, members: u8) {
        let both = self.figures.iter_mut().zip(&mut self.before).enumerate();
        for (_, (figure, before)) in both.filter(|(m, _)| members >> m & 1 != 0) {
            let now = figure.pose();
            figure.go_back(before);
            *before = now;
        }
        self.pairs.follow(&self.figures);
        self.pairs.arrive();
        self.list();
    }

    /// Before anything has pulled, the limits that are touched are in force. Where somebody goes on it's known which are.
    fn press_touched(&mut self) {
        for row in self.rows.list.iter_mut().filter(|row| row.only_pushes) {
            row.on = row.can_change() && row.error < R::of(TOUCHING);
        }
    }

    /// Who has an arm that gets no farther in this solve and isn't there yet, a bit each.
    fn swinging(&self, swings: &[Swings<R>; MEMBERS]) -> u8 {
        let all = self.figures.iter().zip(swings.iter().zip(&self.pace)).enumerate();
        all.fold(0, |who, (m, (figure, (swings, pace)))| {
            who | u8::from(pace.is_some_and(|pace| swings.go_on(figure, pace))) << m
        })
    }

    /// Works out how stiff each joint is this time, and what each row wants.
    fn set_out(&mut self, began: &[Began<R>; MEMBERS], swings: &mut [Swings<R>; MEMBERS]) {
        for (m, figure) in self.figures.iter().enumerate() {
            let mut eases =
                if self.goes_on(m) { self.eases[m] } else { stiffened(figure, m, &self.rows.list) };
            let offset = figure.offset();
            let back = &mut self.back[m];
            // What's stiffened goes the smaller part of its way back.
            if figure.root_moves() {
                back.root = offset.root.times(-(eases.root / figure.eases.root));
            }
            for s in 0..SEGMENTS {
                if figure.turning >> s & 1 != 0 {
                    back.turns[s] = offset.turns[s].times(-(eases.turns[s] / figure.eases.turns[s]));
                }
            }
            if let Some(pace) = self.pace[m] {
                swings[m].hold_back(figure, &began[m], pace, &offset, &mut eases, back);
            }
            self.eases[m] = eases;
        }
        self.going_on = 0;
        self.matrix.forget();
        self.wanted.clear();
        self.want();
    }

    /// Works out what each row wants that it isn't known of yet.
    fn want(&mut self) {
        let mut motion = [[Motion::default(); SEGMENTS]; MEMBERS];
        for (m, figure) in self.figures.iter().enumerate() {
            motion[m] = motions(figure, &self.back[m], self.rows.carrying[m]);
        }
        let new = &self.rows.list[self.wanted.len()..];
        self.wanted.extend(new.iter().map(|row| -row.error - row.push.change(&motion, &self.back)));
    }

    /// Finds which rows that only push are in force, with every goal in force: solves, lets go of those that would pull,
    /// takes up those that the step would break, and solves again. Gives who is of a part in which some are still wrong, a bit
    /// each, where it gave up with the last solution standing. In the other parts that one is right.
    ///
    /// All that are wrong change at once while that leaves fewer wrong, and otherwise one at a time (block pivoting: Júdice
    /// and Pires 1994). The one that's most wrong gets there in the fewest rounds. Only a fixed order is sure to end, so
    /// after many rounds it's that.
    ///
    /// People who stand in one place can take thousands of rounds. So the whole solve has a stock of them
    /// ([`SPARE_ROUNDS`]), and so much work that they may take ([`Room::work`]). Where either is used up it ends.
    fn press(&mut self) -> u8 {
        let (mut fewest, mut chances) = (usize::MAX, ROUNDS_WITHOUT_GAIN);
        let mut round = 0;
        loop {
            let motion = self.pull();
            let strongest = self.rows.list.iter().fold(R::ZERO, |most, row| most.max(row.pull.abs()));
            let least = strongest * R::of(-LET_GO);
            let brings = |row: &Row<R>| row.error + row.push.change(&motion, &self.step) + row.loose;
            self.wrong.clear();
            self.wrong.extend((0..self.rows.list.len() as u16).filter(|&at| {
                let row = &self.rows.list[usize::from(at)];
                row.only_pushes
                    && row.can_change()
                    && !row.waits
                    && if row.on { row.pull < least } else { brings(row) < R::of(-TAKE_UP) }
            }));
            let Some(last) = self.wrong.len().checked_sub(1) else { return 0 };
            if self.spare == 0 || self.has_spent_all() {
                let list = &self.rows.list;
                let wrong = self.wrong.iter().fold(0, |who, &at| who | list[usize::from(at)].members());
                return Parts::of(list).with(wrong);
            }
            self.spare -= 1;
            let change = if self.wrong.len() < fewest {
                (fewest, chances) = (self.wrong.len(), ROUNDS_WITHOUT_GAIN);
                0..=last
            } else if chances > 0 {
                chances -= 1;
                0..=last
            } else if round < WORST_FIRST {
                // How hard it would pull, against the strongest, or how far it breaks, against the longest way.
                let went = self.lengths(R::of(SETTLED_ARM)).into_iter().fold(R::ZERO, R::max);
                let how = |at: usize| {
                    let row = &self.rows.list[usize::from(self.wrong[at])];
                    if row.on { -row.pull / strongest } else { -brings(row) / went }
                };
                let first = (0, how(0));
                let (worst, _) =
                    (1..=last).map(|at| (at, how(at))).fold(first, |a, b| if b.1 > a.1 { b } else { a });
                worst..=worst
            } else {
                last..=last
            };
            for &at in &self.wrong[change] {
                self.rows.list[usize::from(at)].on ^= true;
            }
            round += 1;
        }
    }

    /// Solves for the pulls with the rows that are in force, and for the step they make. Gives how that moves each segment.
    fn pull(&mut self) -> [[Motion<R>; SEGMENTS]; MEMBERS] {
        self.rows.make_fit();
        self.matrix.solve(&self.figures, &self.eases, &mut self.rows, Wanted::Listed(&self.wanted));
        let mut motion = [[Motion::default(); SEGMENTS]; MEMBERS];
        for (m, figure) in self.figures.iter().enumerate() {
            let mut moves = pulled(figure, m, &self.rows.list, &self.eases[m]);
            moves.add(&self.back[m]);
            self.step[m] = moves;
            motion[m] = motions(figure, &moves, self.rows.carrying[m]);
        }
        for at in 0..self.rows.list.len() {
            let row = &self.rows.list[at];
            if row.is_under_way() {
                self.rows.list[at].loose = if row.on {
                    // What its own pull doesn't account for.
                    -(row.error + row.push.change(&motion, &self.step) + row.softness * row.pull)
                } else {
                    self.matrix.loose(at, &self.rows, &self.eases)
                };
            }
        }
        motion
    }

    /// The longest way that the step moves anything of each member, in metres, with a turn counted `arm` a radian.
    fn lengths(&self, arm: R) -> [R; MEMBERS] {
        let mut lengths = [R::ZERO; MEMBERS];
        for (length, moves) in lengths.iter_mut().zip(&self.step) {
            *length = moves.length(arm);
        }
        lengths
    }

    /// How much of the step each member takes, by how it and the last one of all in their part agree (Aitken: Küttler and
    /// Wall 2008): more where both go one way, less where they go to and fro. Whoever has just begun has no say.
    fn relaxation(&self, parts: &Parts) -> [R; MEMBERS] {
        let mut agree = [[R::ZERO; 2]; MEMBERS];
        for (m, ((figure, now), last)) in self.figures.iter().zip(&self.step).zip(&self.last).enumerate() {
            let Some((last, taken)) = last else { continue };
            let [both, apart] = &mut agree[parts.part(m)];
            let mut along = R::ZERO;
            let mut count = |now: Vector<R>, last: Vector<R>, ease: R| {
                let change = now - last;
                let by = R::ONE / ease;
                along = along + last.dot(change) * by;
                *apart = *apart + change.squared() * by;
            };
            if figure.root_moves() {
                count(now.root, last.root, figure.eases.root);
            }
            for s in (0..SEGMENTS).filter(|s| figure.turning >> s & 1 != 0) {
                count(now.turns[s], last.turns[s], figure.eases.turns[s]);
            }
            *both = *both + along * *taken;
        }
        let [least, most] = RELAXATION.map(R::of);
        std::array::from_fn(|m| {
            let [both, apart] = agree[parts.part(m)];
            if both > R::ZERO {
                // It goes on the same way and is longer than the last, which the rule below would take for a jump back.
                most
            } else if apart > R::ZERO {
                (-both / apart).max(least).min(most)
            } else {
                R::ONE
            }
        })
    }

    /// Keeps the final step of a solve out of what its rows kept it clear of. They hold for the step as it was solved, so a
    /// part that goes farther can come into somebody. Any other step has one after it to mend that. Here a part goes past
    /// its own length only as far as leaves each limit and pair it nears within [`MAY_PASS`].
    fn stop_short(&self, parts: &Parts, shares: &mut [R; MEMBERS]) {
        let count = self.figures.len();
        if shares[..count].iter().all(|&share| share <= R::ONE) {
            return;
        }
        let mut motion = [[Motion::default(); SEGMENTS]; MEMBERS];
        for (m, figure) in self.figures.iter().enumerate() {
            motion[m] = motions(figure, &self.step[m], self.rows.carrying[m]);
        }
        let mut most = [R::of(RELAXATION[1]); MEMBERS];
        for row in self.rows.list.iter().filter(|row| row.only_pushes) {
            let most = &mut most[parts.part(row.members().trailing_zeros() as usize)];
            let (room, nears) = (row.error + R::of(MAY_PASS), -row.push.change(&motion, &self.step));
            if nears > R::ZERO && nears * *most > room {
                *most = (room / nears).max(R::ONE);
            }
        }
        for (m, share) in shares.iter_mut().enumerate().take(count) {
            *share = share.min(most[parts.part(m)]);
        }
    }

    /// Takes so much of each member's step, or as much as their part may. Nobody goes farther in a solve than their
    /// [pace](Member::pace) lets them, and those of a part who may go as far as each other take the same share, so that what
    /// they hold comes no farther apart. Where that would leave it open, the step is taken [in order](held).
    fn take_step(&mut self, parts: &Parts, omegas: [R; MEMBERS], began: &[Began<R>; MEMBERS]) -> Taken<R> {
        let longest = parts.most(&self.lengths(R::of(STEP_MOVE / STEP_TURN)));
        let mut shares: [R; MEMBERS] = std::array::from_fn(|m| {
            let (most, omega) = (longest[m], omegas[m]);
            if omega * most > R::of(STEP_MOVE) { R::of(STEP_MOVE) / most } else { omega }
        });
        let (whole, mut held_back) = (shares, 0);
        if self.pace.iter().any(Option::is_some) {
            let count = self.figures.len();
            // As far as each may go themselves.
            let mut own = shares;
            for (m, own) in own.iter_mut().enumerate().take(count) {
                let (Some(pace), figure) = (self.pace[m], &self.figures[m]) else { continue };
                *own = began[m].within(figure, None, &motions(figure, &self.step[m], !0), pace, *own);
            }
            for (m, share) in shares.iter_mut().enumerate().take(count) {
                let Some(pace) = self.pace[m] else { continue };
                let beside = (0..count).filter(|&other| parts.part(other) == parts.part(m));
                let bound = beside.filter(|&other| self.pace[other].is_some_and(|others| others <= pace));
                let least = bound.fold(*share, |least, other| least.min(own[other]));
                if least < *share {
                    *share = least;
                    held_back |= 1 << m;
                }
            }
        }
        if held_back != 0 && self.would_open(held_back, &shares) {
            return self.take_in_order(parts, whole, held_back, began);
        }
        for (m, by) in shares.into_iter().enumerate().take(self.figures.len()) {
            let moves = self.step[m];
            self.move_by(m, &moves, by);
        }
        Taken { shares, held_back }
    }

    /// Moves member `m` by so much of `moves`.
    fn move_by(&mut self, m: usize, moves: &Moves<R>, by: R) {
        let (figure, limits) = (&mut self.figures[m], &mut self.limits[m]);
        for s in (1..SEGMENTS).filter(|s| figure.turning >> s & 1 != 0) {
            let [x, y, z] = moves.turns[s].0.map(R::abs);
            limits.turned(s, (x + y + z) * by);
        }
        figure.step(moves, by);
    }
}

/// Whether a pose has as good as arrived, after a step as long as `went` of which it took `omega`. The way that's left
/// is what all the next steps come to if each shrinks as this one did from the one `before`. A step that didn't shrink
/// has no end in sight, unless as many of it as a solve can have come to no more than that way: whoever has arrived still
/// moves by what rounding leaves, and that doesn't shrink.
fn stands_still<R: Real>(omega: R, went: R, before: R) -> bool {
    // omega went / (1 - went / before) is that way, with this step in it.
    let way = R::of(SETTLED_WAY);
    went * R::of(u8::MAX.into()) <= way
        || went < R::of(SETTLED_STEP) && omega * went * before <= way * (before - went)
}

/// What's asked must be something the crate can answer: whole numbers of the right things.
fn check(problem: &Problem<'_>) -> Result<(), Unsolved> {
    for member in problem.members {
        check_target(member.target)?;
        if member.pace.is_some_and(f32::is_nan) {
            return Err(Unsolved::NotFinite);
        }
    }
    for goal in problem.goals {
        if goal.kind == ContactKind::KeepOut {
            // It's for two segments that have a capsule and could be apart.
            let on = goal.ends.map(|site| match site {
                Site::On { member, segment, .. } => Some((member, segment.index())),
                Site::At(_) => None,
            });
            match on {
                [Some((m, a)), Some((n, b))]
                    if has_capsule(a) && has_capsule(b) && !(m == n && joined_by_a_joint(a, b)) => {}
                _ => return Err(Unsolved::Mismatched),
            }
        }
        // What a facing reads besides the normals: of the first end the tangent, of the second only for a whole frame.
        let frame = goal.flags.contains(ContactFlags::ALIGN_FRAME);
        let square = [frame || goal.flags.contains(ContactFlags::ALIGN_NORMAL), frame];
        for (site, square) in goal.ends.iter().zip(square) {
            let (Site::On { place, .. } | Site::At(place)) = site;
            if matches!(site, Site::On { member, .. } if usize::from(*member) >= problem.members.len()) {
                return Err(Unsolved::Mismatched);
            }
            check_point(place.point)?;
            for way in [place.normal, place.tangent] {
                check_unit(&way.to_array())?;
            }
            if square && place.normal.dot(place.tangent).abs() > OFF_SQUARE {
                return Err(Unsolved::Malformed);
            }
        }
        check_point(Vec3::splat(goal.gap))?;
        check_point(Vec3::splat(goal.slide))?;
    }
    for obstacle in problem.obstacles {
        check_point(obstacle.at.translation)?;
        check_unit(&obstacle.at.rotation.to_array())?;
        let size = match obstacle.shape {
            Solid::Capsule { half, radius } => Vec3::new(half, radius, 0.0),
            Solid::Box { half } => half,
        };
        check_point(size)?;
        if size.min_element() < 0.0 {
            return Err(Unsolved::Malformed);
        }
    }
    Ok(())
}

/// Whether a member's target is one that [`solve`](crate::solve()) can read. It refuses a problem for one that isn't, and
/// this says whose it is.
pub fn check_target(target: &[Frame]) -> Result<(), Unsolved> {
    if target.len() != SEGMENTS {
        return Err(Unsolved::Mismatched);
    }
    for frame in target {
        check_point(frame.translation)?;
        check_unit(&frame.rotation.to_array())?;
    }
    Ok(())
}

fn check_point(point: Vec3) -> Result<(), Unsolved> {
    if !point.is_finite() {
        Err(Unsolved::NotFinite)
    } else if point.abs().max_element() > FARTHEST {
        Err(Unsolved::Malformed)
    } else {
        Ok(())
    }
}

/// Checks the numbers of a rotation or of a direction.
fn check_unit(numbers: &[f32]) -> Result<(), Unsolved> {
    let squared = numbers.iter().fold(0.0, |sum, n| sum + n * n);
    if !numbers.iter().all(|n| n.is_finite()) {
        Err(Unsolved::NotFinite)
    } else if (squared - 1.0).abs() > OFF_UNIT {
        Err(Unsolved::Malformed)
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests;
