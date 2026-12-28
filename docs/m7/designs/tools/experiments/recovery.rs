//! Offline AK16 fixed controls. Exact integral units per tick, no rounded clocks.
//! Only the report is retained. Python remains the arbitrary-rational and editable API.
#![forbid(unsafe_code)]
use std::io::{self, Write};

type Time = i128;
const AXES: [u8; 9] = [0, 1, 2, 3, 4, 5, 6, 7, 8];

#[derive(Clone, Copy)]
enum Step {
    Hold,        // no carry
    Zero,        // integer zero, eligible for the unchanged-probe shortcut
    Carry(Time), // includes fractional zero
}

impl Step {
    fn delta(self) -> Time {
        match self {
            Self::Carry(t) => t,
            _ => 0,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct State {
    phase: Time,
    expires: Time, // -unit for no deadline
    credit: bool,
    queued: bool,
    accepted: Option<(usize, Time, u8)>,
}

struct Case {
    name: &'static str,
    unit: Time,
    root: State,
    steps: Vec<Step>,
    count: usize,
    tracks: Option<Vec<[u8; 9]>>,
}

impl Case {
    fn new(name: &'static str, unit: Time, steps: Vec<Step>, count: usize) -> Self {
        Self {
            name,
            unit,
            steps,
            count,
            tracks: None,
            root: State {
                phase: 0,
                expires: -unit,
                credit: true,
                queued: false,
                accepted: None,
            },
        }
    }

    fn validate(&self) {
        let u = self.unit;
        let r = self.root;
        assert!(u > 0 && u <= Time::MAX / 6);
        assert!(r.phase >= 0 && !r.queued && r.accepted.is_none());
        assert!(r.expires == -u || (2 * u..=r.phase).contains(&r.expires));
        assert!((1..=self.steps.len()).contains(&self.count));
        let mut limit = r.phase.checked_add(2 * u).unwrap();
        for step in &self.steps {
            assert!((0..=2 * u).contains(&step.delta()));
            limit = limit
                .checked_add(step.delta())
                .expect("phase plus lifetime overflow");
        }
        if let Some(t) = &self.tracks {
            assert_eq!(t.len(), self.steps.len());
            assert!(t.iter().flatten().all(|&d| d < 9));
        }
    }

    fn headings(&self, i: usize) -> [u8; 9] {
        self.tracks.as_ref().map_or(AXES, |rows| rows[i])
    }

    fn advance(&self, mut s: State, i: usize, press: bool, heading: u8) -> State {
        let step = self.steps[i];
        if matches!(step, Step::Hold) {
            s.queued |= press;
            return s;
        }
        if press || s.queued {
            s.expires = s.phase + 2 * self.unit;
        }
        s.queued = false;
        let first = s.phase.max(3 * self.unit);
        s.phase += step.delta();
        if s.credit && first < s.phase && first < 6 * self.unit && first < s.expires {
            s.credit = false;
            s.expires = -self.unit;
            s.accepted = Some((i, first, heading));
        }
        s
    }
}

struct Record {
    dispatch: usize,
    deadline: Time,
    hit: usize,
    local: Time,
    headings: [u8; 9],
}

struct Archive<'a> {
    source: &'a Case,
    phases: Vec<Time>,
    records: Vec<Record>,
}

impl<'a> Archive<'a> {
    fn capture(c: &'a Case) -> Self {
        c.validate();
        let n = c.steps.len();
        let mut phases = Vec::with_capacity(n + 1);
        phases.push(c.root.phase);
        for (i, step) in c.steps.iter().enumerate() {
            phases.push(phases[i] + step.delta());
        }
        // Independently derive change points backwards. n denotes no event.
        let mut records = Vec::with_capacity(c.count);
        let (mut dispatch, mut hit, mut local) = (n, n, 0);
        for i in (0..n).rev() {
            if !matches!(c.steps[i], Step::Hold) {
                dispatch = i;
                let start = phases[i].max(3 * c.unit);
                if c.root.credit && start < phases[i + 1].min(6 * c.unit) {
                    hit = i;
                    local = start;
                }
            }
            if i < c.count {
                let deadline = if dispatch == n {
                    c.root.expires
                } else {
                    phases[dispatch] + 2 * c.unit
                };
                let accepted = hit < n && local < deadline;
                records.push(Record {
                    dispatch,
                    deadline,
                    hit: if accepted { hit } else { n },
                    local,
                    headings: if accepted { c.headings(hit) } else { [0; 9] },
                });
            }
        }
        records.reverse();
        Self {
            source: c,
            phases,
            records,
        }
    }

    // The ordinary verifier needs one comparison at a time. The simultaneous
    // readers below deliberately collect and hold both complete rows.
    fn boundaries(&self, press: usize, axis: usize) -> impl Iterator<Item = State> + '_ {
        let r = &self.records[press];
        self.phases.iter().enumerate().map(move |(k, &phase)| {
            if k > r.hit {
                State {
                    phase,
                    credit: false,
                    queued: false,
                    expires: -self.source.unit,
                    accepted: Some((r.hit, r.local, r.headings[axis])),
                }
            } else {
                State {
                    phase,
                    queued: press < k && k <= r.dispatch,
                    expires: if k > r.dispatch {
                        r.deadline
                    } else {
                        self.source.root.expires
                    },
                    ..self.source.root
                }
            }
        })
    }
}

#[derive(Default, Debug, PartialEq, Eq)]
struct Work {
    advances: usize,
    projections: usize,
    holds: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Cold,
    Prefix,
    Factored,
}

// Only for a validated full sweep. Positive carries exclude held probes
// and queues. With credit every press must hit on that step, with one
// heading per projection. Otherwise retain the existing cache and counts.
fn can_roll(c: &Case) -> bool {
    if c.count != c.steps.len() {
        return false;
    }
    let mut phase = c.root.phase;
    for (i, step) in c.steps.iter().enumerate() {
        let delta = step.delta();
        if delta <= 0
            || c.root.credit
                && (!(3 * c.unit..6 * c.unit).contains(&phase) || !permutation(c.headings(i)))
        {
            return false;
        }
        phase += delta;
    }
    true
}

fn permutation(directions: [u8; 9]) -> bool {
    directions.iter().fold(0u16, |mask, &d| mask | (1 << d)) == (1 << 9) - 1
}

// Boundaries 0..=press are already the unpressed prefix. No future
// request can borrow this suffix, so scalar replay can overwrite it.
fn roll(
    c: &Case,
    mut emit: impl FnMut(usize, usize, &[State]) -> io::Result<()>,
) -> io::Result<Work> {
    let mut work = Work::default();
    let n = c.steps.len();
    let mut row = vec![c.root; n + 1];
    for press in 0..n {
        let directions = c.headings(press);
        let start = row[press];
        let mut post = c.advance(start, press, true, directions[0]);
        work.advances += 1;
        row[press + 1] = post;
        for (offset, next) in row[press + 2..].iter_mut().enumerate() {
            post = c.advance(post, press + 1 + offset, false, 0);
            *next = post;
            work.advances += 1;
        }
        emit(press, 0, &row)?;
        for (axis, &d) in directions.iter().enumerate().skip(1) {
            if c.root.credit {
                for state in &mut row[press + 1..] {
                    state.accepted.as_mut().unwrap().2 = d;
                }
                work.projections += n - press;
            }
            emit(press, axis, &row)?;
        }
        // Only after every reader returns, restore one unpressed boundary.
        // This builds the full baseline incrementally, including its end.
        row[press + 1] = c.advance(start, press, false, 0);
        work.advances += 1;
    }
    Ok(work)
}

// Replay every required scalar transition for each axis. Prefix mode
// advances one clean boundary after each press and finishes the unpressed
// schedule even when the sweep requests only a subset of starts.
fn replay(
    c: &Case,
    mode: Mode,
    mut emit: impl FnMut(usize, usize, &[State]) -> io::Result<()>,
) -> io::Result<Work> {
    let n = c.steps.len();
    let mut row = vec![c.root; n + 1];
    let mut work = Work::default();
    for press in 0..c.count {
        let start = if mode == Mode::Cold { 0 } else { press };
        for axis in 0..9 {
            let mut state = row[start];
            for (offset, slot) in row[start + 1..].iter_mut().enumerate() {
                let i = start + offset;
                let heading = if i < press { 0 } else { c.headings(i)[axis] };
                state = c.advance(state, i, i == press, heading);
                *slot = state;
                work.advances += 1;
            }
            emit(press, axis, &row)?;
        }
        if mode == Mode::Prefix {
            row[press + 1] = c.advance(row[press], press, false, 0);
            work.advances += 1;
        }
    }
    if mode == Mode::Prefix {
        for i in c.count..n {
            row[i + 1] = c.advance(row[i], i, false, 0);
            work.advances += 1;
        }
    }
    Ok(work)
}

fn produce<const RESTAMP: bool, const ROLL: bool>(
    c: &Case,
    mode: Mode,
    mut emit: impl FnMut(usize, usize, &[State]) -> io::Result<()>,
) -> io::Result<Work> {
    if mode != Mode::Factored {
        return replay(c, mode, emit);
    }
    if ROLL && RESTAMP && can_roll(c) {
        return roll(c, emit);
    }
    // Without a credit there is no acceptance stamp to change.
    if RESTAMP && !c.root.credit {
        return produce::<false, false>(c, mode, emit);
    }
    let n = c.steps.len();
    let mut work = Work::default();
    let mut base = Vec::with_capacity(n + 1);
    base.push(c.root);
    for i in 0..n {
        base.push(c.advance(base[i], i, false, 0));
        work.advances += 1;
    }
    let mut variants: [Vec<State>; 9] = std::array::from_fn(|_| Vec::new());
    // The synchronous receiver borrows a row only for the call.
    let mut row = Vec::with_capacity(n + 1);
    'request: for press in 0..c.count {
        row.clear();
        row.extend_from_slice(&base[..=press]);
        // A prior queued press may already own the suffix starting here.
        // Keep that cache in use, including its original work accounting.
        let fresh = !matches!(
            variants[0].first().and_then(|s| s.accepted),
            Some((i, _, _)) if i == press
        );
        let directions = c.headings(press);
        let direct = RESTAMP && fresh && (c.tracks.is_none() || permutation(directions));
        let mut hit = None;
        for i in press..n {
            let s = row[i];
            if i > press
                && (matches!(c.steps[i], Step::Hold)
                    || matches!(c.steps[i], Step::Zero) && !s.queued)
            {
                row.push(s);
                work.holds += 1;
                continue;
            }
            let heading = if direct && i == press {
                directions[0]
            } else {
                0
            };
            let post = c.advance(s, i, i == press, heading);
            work.advances += 1;
            if let Some((_, local, _)) = post.accepted {
                // Only an immediate acceptance has no future press reader.
                // Each heading occurs once. The receiver releases the borrow
                // before the next projection can change any stamp in the row.
                if direct && i == press {
                    row.push(post);
                    for j in i + 1..n {
                        row.push(c.advance(row[j], j, false, 0));
                        work.advances += 1;
                    }
                    emit(press, 0, &row)?;
                    for (axis, &d) in directions.iter().enumerate().skip(1) {
                        for state in &mut row[i + 1..] {
                            state.accepted.as_mut().unwrap().2 = d;
                        }
                        work.projections += n - i;
                        emit(press, axis, &row)?;
                    }
                    continue 'request;
                }
                // Never carry suffixes across schedules or different post states.
                if variants[0].first() != Some(&post) {
                    for suffix in &mut variants {
                        suffix.clear();
                    }
                    let neutral = &mut variants[0];
                    neutral.push(post);
                    for j in i + 1..n {
                        neutral.push(c.advance(*neutral.last().unwrap(), j, false, 0));
                        work.advances += 1;
                    }
                }
                hit = Some((i, local));
                break;
            }
            row.push(post);
        }
        for axis in 0..9 {
            if let Some((i, local)) = hit {
                let heading = c.headings(i)[axis];
                let h = usize::from(heading);
                if variants[h].is_empty() {
                    let (neutral, other) = variants.split_first_mut().unwrap();
                    other[h - 1].extend(neutral.iter().map(|&s| State {
                        accepted: Some((i, local, heading)),
                        ..s
                    }));
                    work.projections += neutral.len();
                }
                row.truncate(i + 1);
                row.extend_from_slice(&variants[h]);
            }
            emit(press, axis, &row)?;
        }
    }
    Ok(work)
}

fn write_row(
    out: &mut dyn Write,
    name: &str,
    press: usize,
    axis: usize,
    row: &[State],
) -> io::Result<()> {
    for (k, s) in row.iter().enumerate() {
        write!(
            out,
            "{name} {press} {axis} {k} {} {} {} {}",
            s.phase,
            u8::from(s.credit),
            u8::from(s.queued),
            s.expires
        )?;
        match s.accepted {
            Some((i, t, d)) => writeln!(out, " {i} {t} {d}")?,
            None => writeln!(out)?,
        }
    }
    Ok(())
}

fn verify(archive: &Archive, mut evidence: Option<&mut dyn Write>) -> io::Result<String> {
    use std::fmt::Write as _;
    let c = archive.source;
    let (mut pending, mut accepted) = (0, 0);
    let mut work = String::new();
    let n = archive.phases.len();
    let traces = archive.records.len() * 9;
    for (mode, label) in [
        (Mode::Cold, "cold"),
        (Mode::Prefix, "prefix"),
        (Mode::Factored, "factored"),
    ] {
        let mut next = 0;
        let cost = produce::<true, true>(c, mode, |press, axis, row| {
            assert_eq!((press, axis), (next / 9, next % 9));
            next += 1;
            // Iterator equality checks all fields, including both end points,
            // and rejects a length mismatch on either side.
            assert!(
                row.iter().copied().eq(archive.boundaries(press, axis)),
                "{} {label} trace differs at press {press}, axis {axis}",
                c.name
            );
            if mode == Mode::Cold {
                let last = row.last().unwrap();
                pending += usize::from(last.queued || last.expires > last.phase);
                accepted += usize::from(last.accepted.is_some());
                if let Some(out) = &mut evidence {
                    write_row(*out, c.name, press, axis, row)?;
                }
            }
            Ok(())
        })?;
        assert_eq!(next, traces);
        if !work.is_empty() {
            work.push_str(",\n");
        }
        write!(
            work,
            r#"      "{label}": {{
        "advances": {},
        "projections": {},
        "holds_reused": {},
        "rows": {}
      }}"#,
            cost.advances,
            cost.projections,
            cost.holds,
            cost.advances + cost.projections
        )
        .unwrap();
    }
    if c.name != "fixture" && evidence.is_none() {
        assert_eq!(pending, 0);
    }
    if c.name == "all_hit" {
        assert_eq!(accepted, traces);
    }
    Ok(format!(
        r#"  "{}": {{
    "traces": {traces},
    "observations": {},
    "pending": {pending},
    "accepted": {accepted},
    "work": {{
{work}
    }},
    "archive": {{
      "phases": {n},
      "records": {}
    }}
  }}"#,
        c.name,
        traces * n,
        archive.records.len()
    ))
}

fn cases(dense: bool) -> Vec<Case> {
    use Step::{Carry as C, Hold, Zero};
    let mut fixture = vec![C(1), C(1), C(1), Hold, Zero, C(1), C(1), C(1), C(1), C(1)];
    let mut rows = vec![Case::new("fixture", 1, fixture.clone(), 10)];
    fixture.push(C(1));
    rows.push(Case::new("through_expiry", 1, fixture, 10));
    if dense {
        let mut long = vec![C(1); 64];
        long.push(C(2));
        rows.push(Case::new("long", 1, long, 64));
        let mut quarter = vec![C(1); 32];
        quarter.push(C(8));
        rows.push(Case::new("fractional", 4, quarter, 32));
        rows.push(hit_case(None));
    }
    rows
}

fn hit_case(revision: Option<usize>) -> Case {
    let mut c = Case::new("all_hit", 32, vec![Step::Carry(1); 64], 64);
    c.root.phase = 96;
    c.tracks = revision.map(|r| {
        (0..64)
            .map(|i| AXES.map(|a| ((usize::from(a) + 2 * i + r) % 9) as u8))
            .collect()
    });
    c
}

fn adversarial() -> Vec<Case> {
    use Step::{Carry as C, Hold, Zero};
    let mut paused = Case::new(
        "paused",
        2,
        vec![Hold, Zero, C(0), C(1), Hold, C(4), C(1), C(4)],
        8,
    );
    paused.root.phase = 5;
    paused.root.expires = 5;
    paused.tracks = Some((0..8).map(|i| AXES.map(|a| (a / 3 + 2 * i) % 9)).collect());
    let mut no_credit = Case::new("depleted", 1, vec![C(2), Hold, Zero, C(2), C(2)], 5);
    no_credit.root.credit = false;
    let mut tests = vec![
        paused,
        no_credit,
        Case::new("queued", 1, vec![Hold; 8], 8),
        Case::new("sparse", 1, vec![C(1); 65], 1),
    ];
    let u = 10i128.pow(30);
    for (label, off) in [("before", -1), ("tie", 0), ("after", 1)] {
        let mut c = Case::new(label, u, vec![Hold, Zero, C(2 * u), C(u), C(2 * u)], 5);
        c.root.phase = u + off;
        tests.push(c);
    }
    tests
}

// Both independently changing input streams, archives, reports and decoded
// rows coexist. Every state is checked against scalar replay before release.
fn overlap(a: &Case, b: &Case, mut evidence: Option<&mut dyn Write>) -> io::Result<usize> {
    let books = [Archive::capture(a), Archive::capture(b)];
    for c in [a, b] {
        assert_eq!((c.unit, c.count, c.steps.len()), (32, 64, 64));
        assert!(c.tracks.is_some());
    }
    let reports = [verify(&books[0], None)?, verify(&books[1], None)?];
    let mut seen = 0;
    for press in 0..a.count {
        for axis in 0..9 {
            let rows = books
                .each_ref()
                .map(|book| book.boundaries(press, axis).collect::<Vec<_>>());
            for (revision, (book, row)) in books.iter().zip(&rows).enumerate() {
                let c = book.source;
                // Totals and self-replay cannot tell two copies of one revision
                // apart. Bind every slot, even if a different stale value would
                // still differ from the other reader.
                let heading = ((axis + 2 * press + revision) % 9) as u8;
                assert_eq!(c.headings(press)[axis], heading, "wrong source revision");
                assert_eq!(
                    row[press + 1].accepted,
                    Some((press, 96 + press as Time, heading)),
                    "wrong accepted stamp"
                );
                let mut s = c.root;
                assert_eq!(row[0], s);
                for i in 0..c.steps.len() {
                    s = c.advance(
                        s,
                        i,
                        i == press,
                        if i < press { 0 } else { c.headings(i)[axis] },
                    );
                    assert_eq!(row[i + 1], s);
                }
                if let Some(out) = &mut evidence {
                    write_row(*out, ["retiring", "live"][revision], press, axis, row)?;
                }
                seen += row.len();
            }
        }
    }
    // These two permutations change the accepted stamps but not the totals.
    assert_eq!(reports[0], reports[1]);
    Ok(seen)
}

fn main() -> io::Result<()> {
    let mut out = io::BufWriter::new(io::stdout().lock());
    let args: Vec<_> = std::env::args().skip(1).collect();
    let dense = match args.as_slice() {
        [] => false,
        [flag] if flag == "--dense" => true,
        [flag] if flag == "--evidence" => {
            for c in cases(true).into_iter().chain(adversarial()) {
                verify(&Archive::capture(&c), Some(&mut out))?;
            }
            return out.flush();
        }
        [flag] if flag == "--overlap" || flag == "--overlap-evidence" => {
            let a = hit_case(Some(0));
            let b = hit_case(Some(1));
            if flag == "--overlap" {
                let seen = overlap(&a, &b, None)?;
                writeln!(out, "readers=2 observations={seen}")?;
            } else {
                overlap(&a, &b, Some(&mut out))?;
            }
            return out.flush();
        }
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected --dense, --evidence, --overlap, --overlap-evidence or no arguments",
            ))
        }
    };
    let cases = cases(dense);
    let reports = cases
        .iter()
        .map(|c| verify(&Archive::capture(c), None))
        .collect::<io::Result<Vec<_>>>()?;
    writeln!(
        out,
        r#"{{
{},
  "qualification": "unverified",
  "scope": "offline single-edge control only"
}}"#,
        reports.join(",\n")
    )?;
    out.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checked<const RESTAMP: bool>(c: &Case) -> Work {
        let archive = Archive::capture(c);
        let mut traces = 0;
        let work = produce::<RESTAMP, true>(c, Mode::Factored, |press, axis, row| {
            assert_eq!((press, axis), (traces / 9, traces % 9));
            assert!(row.iter().copied().eq(archive.boundaries(press, axis)));
            traces += 1;
            Ok(())
        })
        .unwrap();
        assert_eq!(traces, c.count * 9);
        work
    }

    #[test]
    fn same_projection_cost_with_delayed_repeated_and_inactive_requests() {
        for c in cases(true).into_iter().chain(adversarial()) {
            assert_eq!(checked::<true>(&c), checked::<false>(&c));
            let n = c.steps.len();
            let sizes = [
                9 * c.count * n,
                n + 9 * (0..c.count).map(|p| n - p).sum::<usize>(),
            ];
            for (mode, advances) in [Mode::Cold, Mode::Prefix].into_iter().zip(sizes) {
                let cost = produce::<true, true>(&c, mode, |_, _, _| Ok(())).unwrap();
                assert_eq!(
                    cost,
                    Work {
                        advances,
                        ..Work::default()
                    }
                );
            }
        }
        // A nonuniform sweep can end beyond the window. Only press phases count.
        let mut c = Case::new(
            "uneven",
            4,
            vec![Step::Carry(1), Step::Carry(2), Step::Carry(8)],
            3,
        );
        c.root.phase = 20;
        c.root.expires = 19;
        c.tracks = Some(vec![AXES, AXES.map(|a| 8 - a), AXES]);
        let check = |c: &Case, eligible| {
            c.validate();
            assert_eq!(can_roll(c), eligible);
            assert_eq!(checked::<true>(c), checked::<false>(c));
        };
        check(&c, true);
        c.root.phase += 1; // Last press is exactly at the excluded upper bound.
        check(&c, false);
        c.root.phase -= 1;
        c.tracks.as_mut().unwrap()[2][8] = 0;
        check(&c, false);
        c.root.credit = false; // Heading cannot influence depleted states.
        check(&c, true);
        c.count -= 1;
        check(&c, false);
        c.count += 1;
        for step in [Step::Hold, Step::Zero, Step::Carry(0)] {
            c.steps[2] = step;
            check(&c, false);
        }
    }

    #[test]
    fn interrupted_delivery_cannot_rewrite_a_retained_row() {
        check_interruption::<false>();
        check_interruption::<true>();
    }

    fn check_interruption<const ROLL: bool>() {
        let c = hit_case(Some(0));
        c.validate();
        let mut retained = Vec::new();
        let result = produce::<true, ROLL>(&c, Mode::Factored, |p, a, row| {
            if (p, a) == (0, 3) {
                retained = row.to_vec();
            }
            if (p, a) == (0, 7) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            Ok(())
        });
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::Interrupted);
        for revision in [1, 0] {
            let next = hit_case(Some(revision));
            assert_eq!(checked::<true>(&next), checked::<false>(&next));
            assert_eq!(retained[64].accepted, Some((0, 96, 3)));
        }
        assert!(retained
            .into_iter()
            .eq(Archive::capture(&c).boundaries(0, 3)));
    }

    // Isolate synchronous row construction on a prebuilt input. Check every
    // field against a closed form before timing. No decoded rows are retained.
    fn check_dense<const RESTAMP: bool, const ROLL: bool>() {
        use std::{hint::black_box, time::Instant};
        for (n, credit, repeats) in [(64, true, 128), (1024, true, 1), (1024, false, 1)] {
            let u = n as Time;
            let mut c = Case::new("timing", u, vec![Step::Carry(2); n], n);
            c.root.phase = 3 * u;
            c.root.credit = credit;
            c.tracks = Some(
                (0..n)
                    .map(|i| AXES.map(|a| ((a as usize + 2 * i + 1) % 9) as u8))
                    .collect(),
            );
            c.validate();
            if ROLL {
                assert!(can_roll(&c));
            }
            let mut seen = 0;
            let expected = produce::<RESTAMP, ROLL>(&c, Mode::Factored, |p, a, row| {
                assert_eq!((p, a, row.len()), (seen / 9, seen % 9, n + 1));
                let time = 3 * u + 2 * p as Time;
                let heading = ((a + 1 + 2 * (p % 9)) % 9) as u8;
                for (k, s) in row.iter().enumerate() {
                    assert_eq!(
                        *s,
                        State {
                            phase: 3 * u + 2 * k as Time,
                            credit: credit && k <= p,
                            queued: false,
                            expires: if !credit && k > p { time + 2 * u } else { -u },
                            accepted: (credit && k > p).then_some((p, time, heading)),
                        }
                    );
                }
                seen += 1;
                Ok(())
            })
            .unwrap();
            assert_eq!(seen, n * 9);
            assert_eq!(expected.advances, n + n * (n + 1) / 2);
            assert_eq!(
                expected.projections,
                if credit { 4 * n * (n + 1) } else { 0 }
            );
            assert_eq!(expected.holds, 0);
            if std::env::var_os("AK16_BENCHMARK_ROWS").is_none() {
                continue;
            }
            let mut elapsed = [0u128; 9];
            for batch in 0..11 {
                let start = Instant::now();
                for _ in 0..repeats {
                    let case = black_box(&c);
                    case.validate();
                    let work = produce::<RESTAMP, ROLL>(case, Mode::Factored, |_, _, row| {
                        black_box(row);
                        Ok(())
                    })
                    .unwrap();
                    assert_eq!(work, expected);
                }
                if batch >= 2 {
                    elapsed[batch - 2] = start.elapsed().as_nanos() / repeats;
                }
            }
            if matches!(
                std::env::var("AK16_BENCHMARK_ROWS").as_deref(),
                Ok("previous" | "rolling")
            ) {
                println!("roll={ROLL} positions={n} credit={credit} samples_ns={elapsed:?}");
            }
            elapsed.sort_unstable();
            println!(
                "restamp={RESTAMP} positions={n} credit={credit} median_ns={}",
                elapsed[4]
            );
        }
    }

    #[test]
    fn cached_dense() {
        check_dense::<false, false>();
    }

    #[test]
    fn restamped_dense() {
        // Exercise both paths normally. Time only one in an isolated child.
        match std::env::var("AK16_BENCHMARK_ROWS").as_deref() {
            Ok("rolling") => check_dense::<true, true>(),
            Ok(_) => check_dense::<true, false>(),
            Err(_) => {
                check_dense::<true, false>();
                check_dense::<true, true>();
            }
        }
    }

    #[test]
    #[should_panic(expected = "wrong source revision")]
    fn equal_totals_cannot_hide_duplicate_revisions() {
        overlap(&hit_case(Some(0)), &hit_case(Some(0)), None).unwrap();
    }

    #[test]
    #[should_panic(expected = "wrong source revision")]
    fn one_bad_live_slot_can_still_differ_from_the_retiring_reader() {
        let mut b = hit_case(Some(1));
        // The final key expects 8 in the retiring reader and 0 in the live one.
        b.tracks.as_mut().unwrap()[63][8] = 7;
        overlap(&hit_case(Some(0)), &b, None).unwrap();
    }

    #[test]
    fn resume_after_dispatch_on_a_zero_carry() {
        let c = cases(false).remove(0);
        let book = Archive::capture(&c);
        // The press at control 3 is queued. Control 4 dispatches it during
        // hitstop. Its phase alone cannot distinguish these two checkpoints.
        let expected: Vec<_> = book.boundaries(3, 8).collect();
        assert_eq!(expected[4].phase, expected[5].phase);
        assert!(expected[4].queued);
        assert!(!expected[5].queued);
        assert_eq!(expected[5].expires, 5);
        let mut s = expected[5];
        for i in 5..c.steps.len() {
            s = c.advance(s, i, false, 8);
            assert_eq!(s, expected[i + 1]);
        }
        assert_eq!(s.accepted, Some((5, 3, 8)));
        assert!(!s.credit);
    }

    #[test]
    fn short_write_aborts_and_retry_starts_at_root() {
        let case = hit_case(None);
        let archive = Archive::capture(&case);
        let mut bytes = [0; 51];
        let err = verify(&archive, Some(&mut &mut bytes[..])).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::WriteZero);
        let mut complete = Vec::new();
        let report = verify(&archive, Some(&mut complete)).unwrap();
        assert_eq!(&complete[..bytes.len()], bytes);
        assert_eq!(report, verify(&archive, None).unwrap());
    }

    #[test]
    #[should_panic(expected = "phase plus lifetime overflow")]
    fn expiry_must_fit_the_exact_clock() {
        let mut case = hit_case(None);
        case.root.phase = Time::MAX - 2 * case.unit;
        Archive::capture(&case);
    }

    #[test]
    #[should_panic]
    fn a_hidden_invalid_heading_is_still_invalid() {
        let mut case = hit_case(Some(0));
        case.root.credit = false;
        case.tracks.as_mut().unwrap()[63][8] = 9;
        Archive::capture(&case);
    }
}

#[cfg(test)]
mod recovery_view;
