// Offline four-loop arithmetic. No unsafe code, dependencies, clocks or grants.
#![forbid(unsafe_code)]

fn masks([a, b, c, d]: [u8; 4]) -> [u8; 4] {
    fn keep(x: u8, y: u8) -> u8 {
        if x == 0 || y == 0 {
            return 0;
        }
        let single = |m: u8| if m.is_power_of_two() { m } else { 0 };
        !(single(x) | single(y))
    }
    let wing = keep(c, d);
    let sky = keep(a, b);
    [wing & a, wing & b, sky & c, sky & d]
}

fn scan(raw: [u8; 4], brace: u8) -> ([u8; 4], [u8; 4]) {
    let mut wins = [0; 4];
    let mut counts = [0; 4];
    // Enumerate joint placements. A first move must have a response in
    // both columns of its row (or both rows of its column for sky first).
    for side in [0, 2] {
        for i in 0..2 {
            for x in [1, 2, 4, 8] {
                if x == brace || x & raw[side + i] == 0 {
                    continue;
                }
                let mut responses = [0; 2];
                for j in 0..2 {
                    for y in [1, 2, 4, 8] {
                        if y != brace && y != x && y & raw[2 - side + j] != 0 {
                            responses[j] += 1;
                        }
                    }
                    if side == 0 {
                        counts[2 * i + j] += responses[j];
                    }
                }
                if !responses.contains(&0) {
                    wins[side + i] |= x;
                }
            }
        }
    }
    (wins, counts)
}

fn main() {
    let mut histogram = [0usize; 4];
    let (mut equal, mut different) = (0, 0);
    for mut n in 0..15usize.pow(4) {
        let raw = [0; 4].map(|_| {
            let digit = 1 + (n % 15) as u8;
            n /= 15;
            digit
        });
        let mut trials = [([0; 4], false); 4];
        for (index, brace) in [1, 2, 4, 8].into_iter().enumerate() {
            let kept = masks(raw.map(|m| m & !brace));
            let (reference, counts) = scan(raw, brace);
            assert_eq!(kept, reference, "{raw:?} brace {brace}");
            let wing = !kept[..2].contains(&0);
            let sky = !kept[2..].contains(&0);
            histogram[wing as usize + 2 * sky as usize] += 1;
            assert_eq!(wing || sky, !counts.contains(&0));
            if wing || sky {
                for &(other, both) in &trials[..index] {
                    if counts == other {
                        equal += 1;
                        different += (both != (wing && sky)) as usize;
                    }
                }
            }
            trials[index] = (counts, wing && sky);
        }
    }
    assert_eq!(histogram, [80516, 3456, 3456, 115072]);
    assert_eq!((equal, different), (13368, 288));
    println!(
        "{} cases, {equal} equal pairs, {different} differences",
        histogram.iter().sum::<usize>()
    );
}
