//! The instruments and the voice. The committed files hold each to its spec, to the bit on macOS
//! arm64. Changing expression order can change the encoded stream.

use std::f64::consts::TAU;

use crate::SAMPLE_RATE;
use crate::spec::{
    Bed, Bells, Chirp, Drums, Line, Pad, Part, Pulse, Rub, Stem, Syllable, Thunder, Toll, Vowel,
};

const NYQUIST: f64 = SAMPLE_RATE as f64 / 2.;
const CHIRP_LENGTH: f64 = 0.09;
const CHIRP_GAP: f64 = 0.13;

/// The full bars, plus any one-shot tail. Only beats under 220 ms can need extra frames.
pub(crate) fn stem(stem: &Stem) -> Vec<f32> {
    let frames = stem.frames_per_beat() as usize * (stem.beats_per_bar * stem.bars) as usize;
    let beat = 60.0 / stem.tempo_bpm;
    let frames = if matches!(&stem.part, Part::Chirp(chirp) if chirp.tune.last().is_some_and(Option::is_some))
    {
        let last = frames - stem.frames_per_beat() as usize;
        frames.max(last + ((CHIRP_GAP + CHIRP_LENGTH) * f64::from(SAMPLE_RATE)).round() as usize)
    } else {
        frames
    };
    let clock = Clock {
        beat,
        bar: beat * f64::from(stem.beats_per_bar),
        beats_per_bar: stem.beats_per_bar,
        bars: stem.bars,
    };
    let mut ring = Ring(vec![0.0; frames]);
    match &stem.part {
        Part::Pad(pad) => play_pad(&mut ring, &clock, pad),
        Part::Pulse(pulse) => play_pulse(&mut ring, &clock, pulse),
        Part::Drums(drums) => play_drums(&mut ring, &clock, drums),
        Part::Bells(bells) => play_bells(&mut ring, &clock, bells),
        Part::Toll(toll) => play_toll(&mut ring, &clock, toll),
        Part::Bed(bed) => play_bed(&mut ring, &clock, bed),
        Part::Chirp(chirp) => play_chirp(&mut ring, &clock, chirp),
        Part::Thunder(thunder) => play_thunder(&mut ring, thunder),
        Part::Rub(rub) => play_rub(&mut ring, &clock, rub),
    }
    ring.0
}

/// A stem's beat and bar, in seconds, and how many of each.
struct Clock {
    beat: f64,
    bar: f64,
    beats_per_bar: u32,
    bars: u32,
}

/// The hertz of MIDI note `note`.
pub(crate) fn hz(note: u8) -> f64 {
    440.0 * 2.0_f64.powf(f64::from(i32::from(note) - 69) / 12.0)
}

/// A ring the loop's length that notes are added into, wrapping.
struct Ring(Vec<f32>);

impl Ring {
    /// Exponential decays still have energy at cutoff. Ease the last five milliseconds down to
    /// zero before mixing, so even a release across the loop seam ends without a step.
    fn decaying(&mut self, start: f64, seconds: f64, mut voice: impl FnMut(f64) -> f64) {
        self.add(start, seconds, |t| {
            let left = ((seconds - t) / 0.005).min(1.);
            voice(t) * (left * left * (3. - 2. * left))
        });
    }

    /// Adds `seconds` of `voice(t)`, from `start` seconds into the loop.
    fn add(&mut self, start: f64, seconds: f64, mut voice: impl FnMut(f64) -> f64) {
        let first = (start * f64::from(SAMPLE_RATE)).round() as usize;
        let frames = (seconds * f64::from(SAMPLE_RATE)) as usize;
        let length = self.0.len();
        for frame in 0..frames {
            let t = frame as f64 / f64::from(SAMPLE_RATE);
            self.0[(first + frame) % length] += voice(t) as f32;
        }
    }
}

/// Noise from a seeded xorshift: the same every run.
struct Noise(u64);

impl Noise {
    /// From -1 to 1.
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1_u64 << 52) as f64 - 1.0
    }
}

/// Each chord held a bar, of six soft harmonics, swelling in over half a second and ringing 0.8 s into
/// the next bar.
fn play_pad(ring: &mut Ring, clock: &Clock, pad: &Pad) {
    const RELEASE: f64 = 0.8;
    let bar_length = clock.bar;
    for (bar, chord) in pad.chords.iter().enumerate() {
        for &note in chord {
            let base = hz(note);
            ring.add(bar as f64 * bar_length, bar_length + RELEASE, |t| {
                let swell = (t / 0.5).min(1.0)
                    * if t > bar_length { (1.0 - (t - bar_length) / RELEASE).max(0.0) } else { 1.0 };
                let tone: f64 = (1..=6)
                    .map(|harmonic| {
                        let h = f64::from(harmonic);
                        // Two oscillators 4 cents apart beat slowly, which reads as a pad.
                        let primary = if base * h < NYQUIST { (TAU * base * h * t).sin() } else { 0. };
                        let second = if base * 1.0023 * h < NYQUIST {
                            (TAU * base * 1.0023 * h * t).sin()
                        } else {
                            0.
                        };
                        (primary + second) / (h * h)
                    })
                    .sum();
                tone * swell
            });
        }
    }
}

/// Each bar's note with its octave, plucked `per_beat` times a beat, the off-beats at 0.7.
fn play_pulse(ring: &mut Ring, clock: &Clock, pulse: &Pulse) {
    for (bar, &note) in pulse.notes.iter().enumerate() {
        let root = hz(note);
        for pluck in 0..clock.beats_per_bar * pulse.per_beat {
            let start = bar as f64 * clock.bar + f64::from(pluck) * clock.beat / f64::from(pulse.per_beat);
            let accent = if pluck % pulse.per_beat == 0 { 1.0 } else { 0.7 };
            ring.decaying(start, 0.3, |t| {
                let octave = if 2. * root < NYQUIST { 0.35 * (TAU * 2.0 * root * t).sin() } else { 0. };
                let tone = (TAU * root * t).sin() + octave;
                tone * (-t / 0.12).exp() * (t / 0.004).min(1.0) * accent
            });
        }
    }
}

/// A kick falling from 125 Hz to 45 Hz, a snare of noise over a 190 Hz knock, and hats of the noise's
/// highs. Noise is drawn bar by bar, snares before hats, so a pattern's change moves what follows.
fn play_drums(ring: &mut Ring, clock: &Clock, drums: &Drums) {
    let rate = f64::from(SAMPLE_RATE);
    let mut noise = Noise(drums.seed);
    let kick = |t: f64| {
        // A sine falling from 125 Hz to 45 Hz, its phase the integral of that sweep.
        let phase = 45.0 * t + 80.0 * 0.04 * (1.0 - (-t / 0.04).exp());
        (TAU * phase).sin() * (-t / 0.25).exp()
    };
    for bar in 0..clock.bars {
        let top = f64::from(bar) * clock.bar;
        let fill = if bar + 1 == clock.bars { drums.fill.as_slice() } else { &[] };
        for &beat in drums.kick.iter().chain(fill) {
            ring.decaying(top + beat * clock.beat, 0.45, kick);
        }
        for &beat in &drums.snare {
            let burst: Vec<f64> = (0..(0.25 * rate) as usize).map(|_| noise.next()).collect();
            ring.decaying(top + beat * clock.beat, 0.25, |t| {
                let sample = burst[((t * rate) as usize).min(burst.len() - 1)];
                0.5 * sample * (-t / 0.09).exp() + 0.4 * (TAU * 190.0 * t).sin() * (-t / 0.06).exp()
            });
        }
        for hat in 0..clock.beats_per_bar * drums.hats_per_beat {
            let burst: Vec<f64> = (0..(0.08 * rate) as usize + 1).map(|_| noise.next()).collect();
            ring.decaying(top + f64::from(hat) * clock.beat / f64::from(drums.hats_per_beat), 0.08, |t| {
                // A first difference of noise: its highs.
                let at = ((t * rate) as usize).min(burst.len() - 2);
                0.18 * (burst[at + 1] - burst[at]) * (-t / 0.025).exp()
            });
        }
    }
}

/// A bell for each note of the tune, a beat apart, struck by frequency modulation and ringing 1.6 s.
fn play_bells(ring: &mut Ring, clock: &Clock, bells: &Bells) {
    for (beat, note) in bells.tune.iter().enumerate() {
        let Some(note) = *note else { continue };
        let carrier = hz(note);
        ring.decaying(beat as f64 * clock.beat, 1.6, |t| {
            // At the top of the register even the first upper sideband can fold.
            let index = if 4.5 * carrier < NYQUIST { 2.5 * (-t / 0.3).exp() } else { 0. };
            (TAU * carrier * t + index * (TAU * 3.5 * carrier * t).sin()).sin()
                * (-t / 0.7).exp()
                * (t / 0.002).min(1.0)
        });
    }
}

/// A great bell's partials, as multiples of its strike note, each with its share and how long it rings, in
/// seconds: the hum an octave down, the strike note, the minor third that makes a bell sound like one, the
/// fifth, the octave, and two upper partials that die first.
const TOLL_PARTIALS: [(f64, f64, f64); 7] = [
    (0.5, 0.6, 3.0),
    (1.0, 1.0, 2.2),
    (1.2, 0.5, 1.6),
    (1.5, 0.3, 1.2),
    (2.0, 0.45, 0.9),
    (2.5, 0.2, 0.5),
    (3.0, 0.15, 0.35),
];

/// A deep bell tolled on each bar's top, ringing on two bars.
fn play_toll(ring: &mut Ring, clock: &Clock, toll: &Toll) {
    for (bar, &note) in toll.notes.iter().enumerate() {
        let strike = hz(note);
        ring.decaying(bar as f64 * clock.bar, 2.0 * clock.bar, |t| {
            let tone: f64 = TOLL_PARTIALS
                .iter()
                .filter(|&&(ratio, ..)| strike * ratio < NYQUIST)
                .map(|&(ratio, share, rings)| share * (TAU * strike * ratio * t).sin() * (-t / rings).exp())
                .sum();
            tone * (t / 0.003).min(1.0)
        });
    }
}

/// Noise through a one-pole low-pass at the bed's corner, swelling once a bar by a raised cosine of `swell`'s
/// depth. The noise runs a quarter-second past the loop's end, and that tail is crossfaded at equal power into
/// the start, so the loop has no seam: the filter's state and the noise come round.
fn play_bed(ring: &mut Ring, clock: &Clock, bed: &Bed) {
    let rate = f64::from(SAMPLE_RATE);
    let frames = ring.0.len();
    // A stem is at least a beat at 300 a minute, 4,800 frames, so the fade is never empty.
    let fade = ((0.25 * rate) as usize).min(frames / 2);
    let mut noise = Noise(bed.seed);
    // The pole for the corner: y += k (x - y), k = 1 - e^(-2 pi f / rate).
    let k = 1.0 - (-TAU * bed.corner_hz / rate).exp();
    let mut held = 0.0;
    // Warm the filter, so the loop's first sample is in its stride.
    for _ in 0..fade {
        held += k * (noise.next() - held);
    }
    let raw: Vec<f64> = (0..frames + fade)
        .map(|_| {
            held += k * (noise.next() - held);
            held
        })
        .collect();
    let bar = clock.bar * rate;
    for (frame, slot) in ring.0.iter_mut().enumerate() {
        let sample = if frame < fade {
            let w = (frame as f64 + 0.5) / fade as f64;
            raw[frame] * w.sqrt() + raw[frames + frame] * (1.0 - w).sqrt()
        } else {
            raw[frame]
        };
        let swell = 1.0 - bed.swell * 0.5 * (1.0 + (TAU * frame as f64 / bar).cos());
        *slot += (sample * swell) as f32;
    }
}

/// A steady bed of noise that jumps up at each catch and dies down after it, and a knock there that rings a twentieth of
/// a second. No two catches come evenly or as hard as each other. The noise is a bed's, so the loop has no seam, and a
/// catch near its end rings on into its start.
fn play_rub(ring: &mut Ring, clock: &Clock, rub: &Rub) {
    let rate = f64::from(SAMPLE_RATE);
    let mut hiss = Ring(vec![0.0; ring.0.len()]);
    play_bed(&mut hiss, clock, &Bed { corner_hz: rub.corner_hz, swell: 0.0, seed: rub.seed });
    let mut noise = Noise(rub.seed ^ 0x5eed);
    let apart = clock.beat / f64::from(rub.catches_per_beat);
    let catches = clock.bars * clock.beats_per_bar * rub.catches_per_beat;
    let mut held = Ring(vec![0.35; ring.0.len()]);
    for catch in 0..catches {
        let start = (f64::from(catch) + 0.3 * (noise.next() + 1.0)) * apart;
        let hard = 0.7 + 0.3 * noise.next();
        // It rises over 3 ms, so that it doesn't click.
        let shape = |t: f64, dies: f64| (t / 0.003).min(1.0) * (-t / dies).exp() * hard;
        held.decaying(start, apart, |t| shape(t, apart / 3.0));
        ring.decaying(start, 0.25, |t| {
            let body = (TAU * rub.knock_hz * t).sin() + 0.4 * (TAU * 2.76 * rub.knock_hz * t).sin();
            rub.knock * body * shape(t, 0.05)
        });
    }
    // A bed softened further down is quieter, by the square root of what's left of it. The knock is beside a hiss that is
    // as loud at any corner.
    let level = (rate / (TAU * rub.corner_hz)).sqrt() * 0.5;
    for ((slot, hiss), held) in ring.0.iter_mut().zip(&hiss.0).zip(&held.0) {
        *slot += hiss * held * level as f32;
    }
}

/// A chirp for each note of the tune, a beat apart: a sine sweeping up a fifth and back in 90 ms, struck and
/// fading, twice in quick succession.
fn play_chirp(ring: &mut Ring, clock: &Clock, chirp: &Chirp) {
    for (beat, note) in chirp.tune.iter().enumerate() {
        let Some(note) = *note else { continue };
        let low = hz(note);
        for (twice, gap) in [(1.0, 0.0), (0.6, CHIRP_GAP)] {
            let mut phase = 0.0;
            ring.add(beat as f64 * clock.beat + gap, CHIRP_LENGTH, |t| {
                let up = (std::f64::consts::PI * t / CHIRP_LENGTH).sin();
                phase += low * (1.0 + 0.5 * up) / f64::from(SAMPLE_RATE);
                (TAU * phase).sin() * up * twice
            });
        }
    }
}

fn thunder_rolls(seconds: f64, noise: &mut Noise) -> [(f64, f64, f64); 4] {
    // Each roll: when it peaks, how long it swells, how high.
    let start = 0.4_f64.min(seconds * 0.4);
    std::array::from_fn(|_| {
        let unit = |noise: &mut Noise| 0.5 * (noise.next() + 1.0);
        let at = start + unit(noise) * (seconds * 0.66 - start);
        (at, 0.6 + unit(noise), 0.5 + unit(noise))
    })
}

/// A thunderclap over the whole stem: a bright crack of noise over its first tenth of a second, then a rumble of
/// noise twice low-passed at 110 Hz with a little through 420 Hz, rising in a quarter second and dying away over a
/// couple of seconds, swelling again at four rolls drawn from the seed in the first two thirds, and drawn down to
/// silence by the stem's end, so nothing rings round to its start.
fn play_thunder(ring: &mut Ring, thunder: &Thunder) {
    let rate = f64::from(SAMPLE_RATE);
    let frames = ring.0.len();
    let seconds = frames as f64 / rate;
    let mut noise = Noise(thunder.seed);
    let pole = |hz: f64| 1.0 - (-TAU * hz / rate).exp();
    let (low, mid, bright) = (pole(110.0), pole(420.0), pole(3_000.0));
    let rolls = thunder_rolls(seconds, &mut noise);
    let (mut first, mut second, mut middle, mut crack) = (0.0, 0.0, 0.0, 0.0);
    for (frame, slot) in ring.0.iter_mut().enumerate() {
        let t = frame as f64 / rate;
        let n = noise.next();
        first += low * (n - first);
        second += low * (first - second);
        middle += mid * (n - middle);
        crack += bright * (n - crack);
        let swells: f64 = rolls
            .iter()
            .map(|&(at, length, height)| {
                let x = (t - at) / length;
                if x.abs() < 1.0 { height * 0.5 * (1.0 + (std::f64::consts::PI * x).cos()) } else { 0.0 }
            })
            .sum();
        let end = (1.0 - t / seconds).max(0.0);
        let body = (t / 0.25).min(1.0) * (-t / 1.8).exp() * (1.0 + swells) * end * end;
        let snap = (-t / 0.03).exp() * (1.0 - (t / 0.1).min(1.0));
        *slot += ((8.0 * second + 1.5 * middle) * body + 0.6 * crack * snap) as f32;
    }
}

/// A vowel's first two formants, in hertz.
fn formants(vowel: Vowel) -> (f64, f64) {
    match vowel {
        Vowel::A => (800.0, 1_250.0),
        Vowel::E => (500.0, 1_850.0),
        Vowel::I => (320.0, 2_300.0),
        Vowel::O => (480.0, 850.0),
        Vowel::U => (360.0, 1_100.0),
    }
}

/// A response peak at `formant` hertz, `width` wide.
fn resonance(frequency: f64, formant: f64, width: f64) -> f64 {
    1.0 / (1.0 + ((frequency - formant) / width).powi(2))
}

/// A line's syllables spoken, with a tenth of a second's quiet either side.
pub(crate) fn line(line: &Line) -> Vec<f32> {
    const GAP: f64 = 0.1;
    const BURST: f64 = 0.035;
    let syllables = &line.syllables;
    let rate = f64::from(SAMPLE_RATE);
    let seconds: f64 = 2.0 * GAP
        + syllables
            .iter()
            .map(|syllable| syllable.seconds + if syllable.burst { BURST } else { 0.0 })
            .sum::<f64>();
    let mut samples = vec![0.0_f32; (seconds * rate) as usize];
    let mut noise = Noise(line.seed);
    let mut at = (GAP * rate) as usize;
    let mut phase = 0.0_f64;
    for (index, &Syllable { vowel, seconds: length, pitch, burst }) in syllables.iter().enumerate() {
        if burst {
            let frames = (BURST * rate) as usize;
            let mut last = 0.0;
            for frame in 0..frames {
                let next = noise.next();
                let envelope = (frame as f64 / frames as f64 * std::f64::consts::PI).sin();
                samples[at + frame] += (0.25 * (next - last) * envelope) as f32;
                last = next;
            }
            at += frames;
        }
        // The vowel glides from the last one's formants, and the pitch to the next syllable's.
        let to = formants(vowel);
        let from = if index > 0 { formants(syllables[index - 1].vowel) } else { to };
        let next_pitch = syllables.get(index + 1).map_or(pitch * 0.92, |next| next.pitch);
        let frames = (length * rate) as usize;
        for frame in 0..frames {
            let t = frame as f64 / frames as f64;
            let glide = (t / 0.3).min(1.0);
            let (f1, f2) = (from.0 + (to.0 - from.0) * glide, from.1 + (to.1 - from.1) * glide);
            let vibrato = 1.0 + 0.012 * (TAU * 5.5 * (at + frame) as f64 / rate).sin();
            let f0 = line.speaker_hz * (pitch + (next_pitch - pitch) * t * t) * vibrato;
            phase += f0 / rate;
            let mut sample = 0.0;
            let mut harmonic = 1.0;
            while harmonic * f0 < 3_400.0 {
                let shape = resonance(harmonic * f0, f1, 90.0) + 0.7 * resonance(harmonic * f0, f2, 130.0);
                sample += shape / harmonic * (TAU * harmonic * phase).sin();
                harmonic += 1.0;
            }
            let envelope = (t * length / 0.015).min(1.0) * ((1.0 - t) * length / 0.03).min(1.0);
            samples[at + frame] += (sample * envelope) as f32;
        }
        at += frames;
    }
    samples
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn even_a_single_fast_beat_contains_every_thunder_roll() {
        for seed in [1, 55, u64::MAX] {
            for seconds in [0.2, 2.] {
                let rolls = thunder_rolls(seconds, &mut Noise(seed));
                for (at, ..) in rolls {
                    assert!(at > 0. && at < 2. * seconds / 3.);
                    if seconds == 2. {
                        assert!(at >= 0.4);
                    }
                }
            }
        }
    }
}
