//! Exact offline fixed-anchor experiment for M7 D5 L16. See proof.md.
#![forbid(unsafe_code)]

mod bench;
mod bind;
mod cases;
mod cover;
mod edge;
mod first_gap;
mod moments;
#[cfg(test)]
mod tests;

const B: usize = 32;
const Q: u16 = 256;
const UNIT: u128 = 1 << 64; // Eight independent uniform coordinates.
const MAX_DRAWS: usize = 28;
type Cuts = [u16; B];
type Weights = [[u128; B]; B];
type Check<T> = Result<T, &'static str>;

/// A cell i is guaranteed covered by this layer iff x <= cuts[i],
/// or (for a pair) x <= left[i] AND y <= right[i]. All profiles
/// have already paid the calibrated margin. A zero threshold never covers.
#[derive(Clone, Debug, Eq, PartialEq)]
enum Layer {
    Single(u8, Cuts),
    Pair(u8, Cuts, u8, Cuts),
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
struct Bucket {
    triangles: u32,
    // None is empty or has no trustworthy extent. Never cull it.
    extent: Option<(u8, u8)>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Sample {
    weight: u16,
    buckets: Vec<Bucket>,
    layers: Vec<Layer>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Rail {
    // True only at the start of a maximal compatible chain.
    start: bool,
    mandatory: u32,
    samples: Vec<Sample>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Actor {
    cap: usize,
    reserved: usize,
    rails: Vec<Rail>,
}

impl Actor {
    fn validate(&self) -> Check<()> {
        if !(1..=MAX_DRAWS).contains(&self.cap) || self.reserved > self.cap {
            return Err("draw cap");
        }
        if self.rails.is_empty() || self.rails.len() > 64 || !self.rails[0].start {
            return Err("chain");
        }
        let mut total = 0;
        for rail in &self.rails {
            let n = rail.samples.first().ok_or("no samples")?.buckets.len();
            if !(1..=B).contains(&n) || rail.mandatory & !cover::bits(n) != 0 {
                return Err("bands");
            }
            if rail.samples.len() > 1024 - total {
                return Err("sample limit");
            }
            total += rail.samples.len();
            for s in &rail.samples {
                if s.weight == 0 || s.buckets.len() != n {
                    return Err("sample");
                }
                let mut indices = 0u64;
                for (i, b) in s.buckets.iter().enumerate() {
                    if let Some((l, r)) = b.extent {
                        if b.triangles == 0 || l as usize > i || i > r as usize || r as usize >= n {
                            return Err("extent");
                        }
                    }
                    indices += u64::from(b.triangles) * 3;
                }
                if indices > u32::MAX.into() {
                    return Err("index count");
                }
                if s.layers.len() > 4 {
                    return Err("layer count");
                }
                let (mut used, mut paired) = (0u8, 0u8);
                for layer in &s.layers {
                    let check = |a: u8, t: &Cuts| -> Check<u8> {
                        if a >= 8 || t[..n].iter().any(|&v| v > Q) || t[n..].iter().any(|&v| v != 0)
                        {
                            return Err("threshold");
                        }
                        Ok(1 << a)
                    };
                    match layer {
                        Layer::Single(a, t) => {
                            let bit = check(*a, t)?;
                            if paired & bit != 0 {
                                return Err("coupled pair");
                            }
                            if !moments::unimodal(&t[..n]) {
                                return Err("nonmonotone");
                            }
                            used |= bit;
                        }
                        Layer::Pair(a, l, b, r) => {
                            let both = check(*a, l)? | check(*b, r)?;
                            if a == b || used & both != 0 {
                                return Err("coupled pair");
                            }
                            if !l[..n].is_sorted() || r[..n].windows(2).any(|w| w[1] > w[0]) {
                                return Err("nonmonotone");
                            }
                            used |= both;
                            paired |= both;
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(not(test))]
fn main() {
    let mut args = std::env::args_os().skip(1);
    match (args.next(), args.next()) {
        (None, None) => {
            cases::check();
            println!("D5 garment passed 32 bands, 4 layers, 5 passes");
        }
        (Some(a), None) if a == "--bench" => bench::run(true),
        (Some(a), None) if a == "--proof" => cases::proof(),
        (Some(a), None) if a == "--report" => cases::report(),
        _ => {
            eprintln!("usage: garment [--proof | --report | --bench]");
            std::process::exit(2);
        }
    }
}
