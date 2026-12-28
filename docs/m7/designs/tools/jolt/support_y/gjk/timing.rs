//! Paired uninstrumented GJK runs. Build ordered subsets before starting any timer.
use super::*;

fn paired(name: &str, input: &[Case], expected: &[ResultBits]) {
    let mut output = vec![ResultBits::Inside; input.len()];
    let reps = (56_169usize * 8).div_ceil(input.len());
    let mut arm = |cached: bool| {
        let start = Instant::now();
        for _ in 0..reps {
            if cached {
                cold::memo_scan(black_box(input), &mut output);
            } else {
                scan::<true>(black_box(input), &mut output);
            }
            black_box(&output);
        }
        let elapsed = start.elapsed().as_nanos();
        verify(&output, expected);
        elapsed
    };
    arm(false);
    arm(true);
    for pair in 0..16 {
        let cold_first = pair % 2 != 0;
        let a = arm(cold_first);
        let b = arm(!cold_first);
        let (axis, cold) = if cold_first { (b, a) } else { (a, b) };
        println!("{name},{pair},{},{reps},{axis},{cold}", input.len());
    }
}

pub(super) fn run(input: &[Case], expected: &[ResultBits]) {
    let mut buckets: [(Vec<Case>, Vec<ResultBits>); 4] = Default::default();
    let mut oracle = RefCell::new(Vec::new());
    for (c, &want) in input.iter().zip(expected) {
        oracle.get_mut().clear();
        let full = Audit {
            inner: Mover::<false>::new(c),
            steps: &oracle,
        };
        assert_eq!(measure(c, &c.target, &full), want);
        let steps = oracle.get_mut();
        let bucket = if steps.iter().all(|s| s.endpoint == steps[0].endpoint) {
            0
        } else {
            match steps.len() {
                2 => 1,
                3 => 2,
                4.. => 3,
                _ => unreachable!(),
            }
        };
        buckets[bucket].0.push(c.clone());
        buckets[bucket].1.push(want);
    }
    assert_eq!(
        buckets.each_ref().map(|b| b.0.len()),
        [7365, 2818, 42345, 3641]
    );
    println!("group,pair,rows,reps,axis_ns,cold_ns");
    paired("all", input, expected);
    for (name, (rows, results)) in ["same", "mixed2", "mixed3", "mixed4plus"]
        .iter()
        .zip(&buckets)
    {
        paired(name, rows, results);
    }
}
