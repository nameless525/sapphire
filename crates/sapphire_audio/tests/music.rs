//! Music and voice lines (M3 A1) through the real mixer, rendered with no device: where a phase change
//! lands in the samples, that the stems keep time with the clock that schedules it, and that the music
//! goes down under a line. The decisions are tested against the mock, in `src/music.rs`.

#![allow(clippy::print_stdout, reason = "the latencies are what the plan's note reports")]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use sapphire_assets::AssetId;
use sapphire_assets::cue::{Bus, Cue, CueNode, HitstopResponse};
use sapphire_assets::mix::{DuckFollow, DuckRule, DuckTarget, Mix};
use sapphire_assets::score::{MAX_STEMS, Phase, Score, Stem};
use sapphire_assets::sound::{DecodedSound, Sound};
use sapphire_assets::voice::{VoiceLine, VoiceLines};
use sapphire_audio::{
    AudioBackend, AudioFrame, AudioSystem, CueRng, CueTarget, Holding, KiraBackend, LineKey, LineRequest,
    Listener, MAX_STREAMS, MusicRequest, OfflineOutput, SoundUse, SpeechRequest,
};

const RATE: u32 = 48_000;
/// A frame of the game at 60 fps, in audio frames.
const GAME_FRAME: usize = RATE as usize / 60;
/// A beat at 120 beats a minute, and a bar of four.
const BEAT: usize = RATE as usize / 2;
const BAR: usize = 4 * BEAT;
/// The mixer's internal buffer: what it sets parameters and starts sounds by.
const BUFFER: usize = 128;

const SCORE: AssetId = AssetId::from_text("5c0e0000-0000-4000-8000-000000000001");
const CLICK: AssetId = AssetId::from_text("5c0e0000-0000-4000-8000-0000000000a0");
const LAYER: AssetId = AssetId::from_text("5c0e0000-0000-4000-8000-0000000000a1");
const LINE: AssetId = AssetId::from_text("5c0e0000-0000-4000-8000-0000000000b0");

/// A bar-long score of two stems: a click on its first frame, always up, which shows where the stems
/// are; and a steady negative level, up only while `running`, which shows where the change landed.
fn system(fade_beats: f32) -> AudioSystem<KiraBackend<OfflineOutput>> {
    let mut system = AudioSystem::new(KiraBackend::<OfflineOutput>::new(RATE).unwrap());
    let mut click = vec![0.0; BAR];
    click[0] = 0.5;
    system.add_sound(CLICK, &DecodedSound { sample_rate: RATE, channels: 1, samples: click });
    system.add_sound(LAYER, &DecodedSound { sample_rate: RATE, channels: 1, samples: vec![-0.25; BAR] });
    system.add_score(
        SCORE,
        Score {
            tempo_bpm: 120.0,
            beats_per_bar: 4,
            bars: 1,
            stems: vec![
                Stem { name: "click".to_owned(), sound: CLICK },
                Stem { name: "layer".to_owned(), sound: LAYER },
            ],
            phases: vec![
                Phase { name: "waiting".to_owned(), play: vec!["click".to_owned()] },
                Phase { name: "running".to_owned(), play: vec!["click".to_owned(), "layer".to_owned()] },
            ],
            fade_beats,
            volume_db: 0.0,
        },
    );
    system
}

/// Plays `phase` for game frames until `until` audio frames have been rendered, keeping the left
/// channel in `out`.
fn play_until(
    system: &mut AudioSystem<KiraBackend<OfflineOutput>>,
    phase: &str,
    lines: &[LineRequest],
    until: usize,
    out: &mut Vec<f32>,
) {
    let mut block = vec![0.0; GAME_FRAME * 2];
    let mut lines = lines;
    while out.len() < until {
        let frame = AudioFrame {
            lines: std::mem::take(&mut lines),
            music: Some(MusicRequest { score: SCORE, phase, instead: None }),
            ..AudioFrame::new(GAME_FRAME as f32 / RATE as f32, Listener::default())
        };
        system.update(&frame, &mut CueRng::new(1));
        system.backend_mut().output_mut().render_into(&mut block);
        out.extend(block.as_chunks::<2>().0.iter().map(|frame| frame[0]));
    }
}

/// Where the music's first frame is in `out`: its first click. The stems wait a game frame for their
/// clock ([`sapphire_audio::AudioBackend::load_music`]), so it's never the output's first.
fn first_beat(out: &[f32]) -> usize {
    out.iter().position(|&sample| sample > 0.25).expect("the music started")
}

#[test]
fn a_phase_change_sounds_on_the_bar_line_and_the_stems_keep_time() {
    let mut system = system(0.0);
    let mut out = Vec::new();
    // Asked a quarter of the way into the first bar's second beat: the next bar line is beat 4.
    play_until(&mut system, "waiting", &[], GAME_FRAME + BEAT + BEAT / 4, &mut out);
    let origin = first_beat(&out);
    play_until(&mut system, "running", &[], origin + 11 * BAR + BEAT, &mut out);
    // And back, a beat into the twelfth loop: it ends on the thirteenth's line.
    let asked_back = out.len();
    play_until(&mut system, "waiting", &[], origin + 13 * BAR, &mut out);

    // The layer's level, the clicks left out: 0 down, 1 up.
    let is_click = |at: usize| at >= origin && (at - origin).is_multiple_of(BAR);
    let level = |at: usize| if is_click(at) { f32::NAN } else { -out[at] / 0.25 };
    let first =
        |from: usize, test: &dyn Fn(f32) -> bool| (from..out.len()).find(|&at| test(level(at))).unwrap();
    // A change with no fade still takes the one internal buffer it lands in, moving in decibels.
    let (in_starts, in_ends) = (first(0, &|level| level > 1e-3), first(0, &|level| level > 0.999));
    let (out_starts, out_ends) =
        (first(asked_back, &|level| level < 0.999), first(asked_back, &|level| level < 1e-3));
    let line_in = (origin + BAR) as i64;
    let line_out = (origin + 12 * BAR) as i64;
    let ms = |frames: i64| frames as f64 * 1e3 / f64::from(RATE);
    let spans = [
        (in_starts as i64 - line_in, in_ends as i64 - line_in),
        (out_starts as i64 - line_out, out_ends as i64 - line_out),
    ];
    println!(
        "the music's first frame: {origin} frames in, a game frame being {GAME_FRAME}; in: from {} to {} frames \
         after the bar line ({:.2} to {:.2} ms); out, eleven loops on: from {} to {} ({:.2} to {:.2} ms)",
        spans[0].0,
        spans[0].1,
        ms(spans[0].0),
        ms(spans[0].1),
        spans[1].0,
        spans[1].1,
        ms(spans[1].0),
        ms(spans[1].1)
    );
    assert!(origin <= GAME_FRAME + BUFFER, "the music took {origin} frames to start");
    // The mixer moves a stem in the buffer its beat falls in: it begins no more than a buffer early and
    // is done no more than a buffer late.
    for (starts, ends) in spans {
        assert!(
            starts >= -(BUFFER as i64) && ends <= BUFFER as i64,
            "the change took frames {starts} to {ends}"
        );
    }
    // Every loop's click is where the clock's bar starts, to the frame.
    for bar in 0..13 {
        let at = origin + bar * BAR;
        assert!(out[at] > 0.2, "bar {bar}'s click isn't at frame {at}: {}", out[at]);
    }
}

#[test]
fn a_fade_starts_on_the_bar_line_and_takes_its_beats() {
    let mut system = system(1.0);
    let mut out = Vec::new();
    play_until(&mut system, "waiting", &[], GAME_FRAME + BEAT, &mut out);
    let origin = first_beat(&out);
    play_until(&mut system, "running", &[], origin + 2 * BAR, &mut out);
    let level = |at: usize| -out[origin + at + 1];
    assert!(level(BAR - BUFFER) < 0.001, "it waited for the bar: {}", level(BAR - BUFFER));
    // A fade linear in decibels, from silence: still quiet halfway through the beat, all the way up
    // after it.
    assert!(level(BAR + BEAT / 2) < 0.05, "{}", level(BAR + BEAT / 2));
    assert!((level(BAR + BEAT + BUFFER) - 0.25).abs() < 0.01, "{}", level(BAR + BEAT + BUFFER));
}

#[test]
fn the_music_goes_down_under_a_line_and_comes_back() {
    let mut system = system(0.0);
    // A mix whose one rule takes the music 10 dB down while a line plays, at once.
    let mut mix = Mix::plain();
    mix.ducking.push(DuckRule {
        when: "voice".to_owned(),
        follow: DuckFollow::Presence,
        attack: 0.0,
        release: 0.0,
        duck: vec![DuckTarget { bus: "music".to_owned(), gain_db: -10.0 }],
    });
    system.set_mix(&mix).unwrap();
    // A line half a second long, of silence, so only the music is heard.
    system.add_sound(
        LINE,
        &DecodedSound { sample_rate: RATE, channels: 1, samples: vec![0.0; RATE as usize / 2] },
    );
    let cue = Cue {
        play: CueNode::one_of(vec![LINE]),
        volume_db: [0.0, 0.0],
        pitch: [1.0, 1.0],
        attenuation: None,
        bus: Bus::Voice,
        hitstop: HitstopResponse::Ignore,
        ..Cue::default()
    };
    system.add_cue(LINE, cue);
    let lines =
        VoiceLines { locale: "ja".to_owned(), lines: vec![VoiceLine { key: "won".to_owned(), cue: LINE }] };
    system.add_voice_lines(&lines).unwrap();
    assert!(system.set_voice_language("ja"));

    let mut out = Vec::new();
    play_until(&mut system, "running", &[], GAME_FRAME + BAR, &mut out);
    let before = -out[out.len() - 1];
    let said = [LineRequest { line: LineKey::of("won"), target: CueTarget::Flat }];
    let asked = out.len();
    play_until(&mut system, "running", &said, asked + RATE as usize / 4, &mut out);
    let under = -out[out.len() - 1];
    // The line ends half a second in; the music is back a bus fade after the frame that sees it end.
    play_until(&mut system, "running", &[], asked + RATE as usize * 3 / 2, &mut out);
    let after = -out[out.len() - 1];
    let ducked = 20.0 * (under / before).log10();
    println!("under a line: {ducked:.2} dB");
    assert!((ducked + 10.0).abs() < 0.5, "the music went {ducked:.2} dB down, not 10");
    assert!((after - before).abs() < 0.001, "it came back to {after}, from {before}");
    assert_eq!(system.stats().lines_asked, 1);
}

fn content() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content")
}

/// A cooked sound from its source under `content/`, as the cook makes it.
fn cooked(path: &str) -> Arc<Sound> {
    let vorbis = std::fs::read(content().join(path)).expect("the sound is in the tree");
    Arc::new(Sound::from_vorbis(vorbis).expect("it cooks"))
}

/// A cue saying `sound` on the voice bus, flat.
fn line_cue(sound: AssetId) -> Cue {
    Cue {
        play: CueNode::one_of(vec![sound]),
        volume_db: [0.0, 0.0],
        pitch: [1.0, 1.0],
        attenuation: None,
        bus: Bus::Voice,
        hitstop: HitstopResponse::Ignore,
        ..Cue::default()
    }
}

/// One game frame of `music` with `lines` asked, the streams' rings filled first as a device's pace would have
/// them (M6 U8b), kept whole in `out`.
fn play_frame(
    system: &mut AudioSystem<KiraBackend<OfflineOutput>>,
    music: Option<MusicRequest<'_>>,
    lines: &[LineRequest],
    out: &mut Vec<f32>,
) {
    play_frame_speaking(system, music, lines, None, out);
}

/// [`play_frame`] with the conversation's line `speech` asked too.
fn play_frame_speaking(
    system: &mut AudioSystem<KiraBackend<OfflineOutput>>,
    music: Option<MusicRequest<'_>>,
    lines: &[LineRequest],
    speech: Option<SpeechRequest>,
    out: &mut Vec<f32>,
) {
    let frame = AudioFrame {
        lines,
        speech,
        music,
        ..AudioFrame::new(GAME_FRAME as f32 / RATE as f32, Listener::default())
    };
    system.update(&frame, &mut CueRng::new(1));
    // False with nothing streamed: the decoded run has no worker to wait for.
    let _settled = system.backend_mut().settle_streams();
    out.extend(system.backend_mut().output_mut().render(GAME_FRAME));
}

/// M6 U8b, the row's done-when: the ward's own score (`lantern`, five stems of four bars), its stems streamed as
/// the game holds them, plays the decoded score's samples bit for bit over 13 times round its loop, through a
/// phase change in, a boss's phase and a change back, with no buffer short of frames and none passed over: so
/// the bar test above, on the clock the decoded stems keep, holds for streamed ones too.
#[test]
fn the_wards_score_streams_bar_exact_over_thirteen_loops() {
    const WARD: AssetId = AssetId::from_text("5c0e0000-0000-4000-8000-0000000000d0");
    let folder = "audio/generated/music";
    let text = std::fs::read_to_string(content().join(folder).join("lantern.score.ron")).unwrap();
    let score = Score::from_document(&text).expect("the shipped score");
    let stems: Vec<(AssetId, Arc<Sound>)> = score
        .stems
        .iter()
        .map(|stem| (stem.sound, cooked(&format!("{folder}/lantern_{}.ogg", stem.name))))
        .collect();
    let beats = score.bars * score.beats_per_bar;
    let looped = f64::from(beats) * 60.0 / f64::from(score.tempo_bpm);
    for (id, stem) in &stems {
        assert_eq!(f64::from(stem.frames) / f64::from(stem.sample_rate), looped, "{id} is the loop's length");
        assert_eq!(Holding::of(stem, SoundUse::Loop { lead_in: 0 }), Holding::Streamed, "{id} streams");
        let decoded = stem.decode().unwrap();
        // Within full scale, a whole stem is held on the 16-bit grid a stream's samples are.
        assert!(decoded.samples.iter().all(|sample| sample.abs() <= 1.0), "{id} is within full scale");
    }
    let loop_frames = (looped * f64::from(RATE)) as usize;
    // Calm, the fight from a beat and a quarter into the second loop, the boss's second wind from halfway through
    // the sixth, and calm again in the twelfth; out to the thirteenth's end. Each phase is asked until its sample.
    let at = |loops: f64| (loops * loop_frames as f64) as usize * 2;
    let phases = [
        ("waiting", at(1.0 + 1.25 / 16.0)),
        ("running", at(5.5)),
        ("tolling", at(11.2)),
        ("waiting", at(13.0)),
    ];
    let render = |streamed: bool, phases: &[(&str, usize)]| {
        let mut system = AudioSystem::new(KiraBackend::<OfflineOutput>::new(RATE).unwrap());
        for (id, stem) in &stems {
            if streamed {
                system.add_streamed_sound(*id, Arc::clone(stem));
            } else {
                system.add_sound(*id, &stem.decode().unwrap());
            }
        }
        system.add_score(WARD, score.clone());
        let mut out = Vec::new();
        for &(phase, until) in phases {
            while out.len() < until {
                play_frame(
                    &mut system,
                    Some(MusicRequest { score: WARD, phase, instead: None }),
                    &[],
                    &mut out,
                );
            }
        }
        let beats_played = system.backend_mut().music_beats().expect("the clock ticks");
        (out, system.stats(), beats_played)
    };
    let (whole, _, beats_whole) = render(false, &phases);
    let (streamed, stats, beats_streamed) = render(true, &phases);
    println!(
        "the ward's score streamed: {} frames, 13 loops of {loop_frames}; {} streams open, {} underruns, {} frames \
         skipped, {beats_streamed:.2} beats on the clock",
        streamed.len() / 2,
        stats.streams.open,
        stats.streams.underruns,
        stats.streams.skipped,
    );
    assert!(whole.iter().any(|sample| *sample != 0.0), "it plays");
    assert!(beats_whole >= f64::from(13 * beats) - 1.0, "{beats_whole} beats: 13 loops on the clock");
    assert_eq!(beats_streamed, beats_whole, "the same clock");
    let first =
        whole.iter().zip(&streamed).position(|(whole, streamed)| whole.to_bits() != streamed.to_bits());
    assert_eq!(first, None, "the streamed score departs from the decoded at a sample");
    assert_eq!(whole.len(), streamed.len());
    assert_eq!(stats.music_phase_changes, 3);
    assert_eq!(
        (stats.streams.open as usize, stats.streams.underruns, stats.streams.skipped),
        (stems.len(), 0, 0)
    );

    // The bar lines, on the streamed score itself: each change lands on the next bar line it can make after it's
    // asked. Where the streamed score first departs from one that stays in the phase before is after that line and
    // within its first beat: the fade begins on the line, and is heard from the first sample its stems sound there.
    let bar = (f64::from(score.beats_per_bar) * 60.0 / f64::from(score.tempo_bpm) * f64::from(RATE)) as usize;
    for change in 1..phases.len() {
        let asked = phases[change - 1].1 / 2;
        let mut stayed = phases[..change].to_vec();
        stayed.push((phases[change - 1].0, (asked + 3 * bar) * 2));
        let (stayed, _, _) = render(true, &stayed);
        let landed = stayed
            .iter()
            .zip(&streamed)
            .position(|(stayed, changed)| stayed.to_bits() != changed.to_bits())
            .unwrap_or_else(|| panic!("the change to {} is heard within two bars", phases[change].0))
            / 2;
        let line = landed / bar * bar;
        println!("the change to {} asked at frame {asked}, heard from {landed}", phases[change].0);
        let name = phases[change].0;
        assert!(line >= asked, "the change to {name} began before it was asked");
        assert!(
            line <= asked.next_multiple_of(bar) + bar,
            "the change to {name} missed the bar lines it could make"
        );
        assert!(landed - line < BEAT, "the change to {name} began {} frames past a bar line", landed - line);
    }
}

/// M6 U8b: a full mixer. Two scores crossfading hold `2 × MAX_STEMS` rings, the old one's until its fade ends,
/// leaving eight for lines. A line past those is refused a ring: one shorter than a virtual voice may wait for is
/// dropped, counted in `dropped_voice_limit`; a longer one waits virtual, counted in `voices_virtualized`, and comes
/// back where it would be once a ring frees. Either way its caption shows: it's among the update's heard lines, at
/// its take's length. No ring runs short meanwhile.
#[test]
fn a_line_past_the_rings_two_scores_and_eight_lines_hold_is_counted_and_captioned() {
    let id = |n: usize| -> AssetId { format!("5c0e0000-0000-4000-8000-0000000001{n:02x}").parse().unwrap() };
    let stem = cooked("audio/generated/music/lantern_pulse.ogg");
    // A take of a second and a little, and one of three seconds.
    let short = cooked("vo/ja/perfect-dodge.ogg");
    let long = cooked("vo/en/guide_greet.ogg");
    for line in [&short, &long] {
        assert_eq!(Holding::of(line, SoundUse::Line), Holding::Streamed, "the game streams it");
    }
    let seconds = |sound: &Sound| f64::from(sound.frames) / f64::from(sound.sample_rate);
    assert!(seconds(&short) < sapphire_audio::SHORTEST_VIRTUAL_SECONDS);
    assert!(seconds(&long) >= sapphire_audio::SHORTEST_VIRTUAL_SECONDS);

    let mut system = AudioSystem::new(KiraBackend::<OfflineOutput>::new(RATE).unwrap());
    let [first, second] = [0, 1].map(|score: usize| {
        let stems: Vec<Stem> = (0..MAX_STEMS)
            .map(|n| {
                let sound = id(score * MAX_STEMS + n);
                system.add_streamed_sound(sound, Arc::clone(&stem));
                Stem { name: format!("s{n}"), sound }
            })
            .collect();
        let play = stems.iter().map(|stem| stem.name.clone()).collect();
        let score_id = id(0x80 + score);
        system.add_score(
            score_id,
            Score {
                tempo_bpm: 120.0,
                beats_per_bar: 4,
                bars: 4,
                stems,
                phases: vec![Phase { name: "running".to_owned(), play }],
                fade_beats: 2.0,
                volume_db: -12.0,
            },
        );
        score_id
    });
    // Eight short lines and a ninth, then a long tenth, each its own cue and sound.
    let lines = MAX_STREAMS - 2 * MAX_STEMS + 2;
    let mut voiced = VoiceLines { locale: "ja".to_owned(), lines: Vec::new() };
    for n in 0..lines {
        let (sound, cue) = (id(0x40 + n), id(0x60 + n));
        system.add_streamed_sound(sound, Arc::clone(if n + 1 < lines { &short } else { &long }));
        system.add_cue(cue, line_cue(sound));
        voiced.lines.push(VoiceLine { key: format!("l{n}"), cue });
    }
    system.add_voice_lines(&voiced).unwrap();
    assert!(system.set_voice_language("ja"));

    let music = |score| Some(MusicRequest { score, phase: "running", instead: None });
    let mut out = Vec::new();
    for _ in 0..30 {
        play_frame(&mut system, music(first), &[], &mut out);
    }
    assert_eq!(system.stats().streams.open as usize, MAX_STEMS);
    let keys: Vec<String> = (0..lines).map(|n| format!("l{n}")).collect();
    let said: Vec<LineRequest> =
        keys.iter().map(|key| LineRequest { line: LineKey::of(key), target: CueTarget::Flat }).collect();
    play_frame(&mut system, music(second), &said, &mut out);
    let heard: Vec<f32> = system.heard_lines().iter().map(|heard| heard.seconds).collect();
    assert_eq!(heard.len(), lines, "every line's caption shows: {heard:?}");
    assert!((f64::from(heard[lines - 2]) - seconds(&short)).abs() < 0.01, "at its take's length: {heard:?}");
    // The streams' counters are the backend's as an update begins.
    play_frame(&mut system, music(second), &[], &mut out);
    let stats = system.stats();
    assert_eq!(stats.streams.open as usize, MAX_STREAMS, "two scores' stems and eight lines");
    assert_eq!(stats.lines_asked as usize, lines);
    assert_eq!(
        (stats.dropped_voice_limit, stats.voices_virtualized),
        (1, 1),
        "the ninth dropped, the tenth waits"
    );

    // The first score fades out over its two beats and the short lines play out: rings free, the long line
    // comes back, and the second score plays on.
    for _ in 0..90 {
        play_frame(&mut system, music(second), &[], &mut out);
    }
    let stats = system.stats();
    assert_eq!(stats.voices_revived, 1, "the waiting line came back once a ring freed");
    assert_eq!(stats.streams.open as usize, MAX_STEMS + 1, "the second score's stems and the long line");
    assert_eq!((stats.streams.underruns, stats.streams.skipped), (0, 0));
}

/// A mixer for the rings' preemption (M6 U8b): `scores` scores of [`MAX_STEMS`] streamed stems each, and a streamed
/// line `l{n}` for each of `takes`, its own cue and sound, plus a long line `talk` for the conversation.
fn preempting(
    scores: usize,
    takes: &[&Arc<Sound>],
) -> (AudioSystem<KiraBackend<OfflineOutput>>, Vec<AssetId>) {
    let id = |n: usize| -> AssetId { format!("5c0e0000-0000-4000-8000-0000000002{n:02x}").parse().unwrap() };
    let stem = cooked("audio/generated/music/lantern_pulse.ogg");
    let mut system = AudioSystem::new(KiraBackend::<OfflineOutput>::new(RATE).unwrap());
    let scores = (0..scores)
        .map(|score| {
            let stems: Vec<Stem> = (0..MAX_STEMS)
                .map(|n| {
                    let sound = id(score * MAX_STEMS + n);
                    system.add_streamed_sound(sound, Arc::clone(&stem));
                    Stem { name: format!("s{n}"), sound }
                })
                .collect();
            let play = stems.iter().map(|stem| stem.name.clone()).collect();
            let score_id = id(0xf0 + score);
            system.add_score(
                score_id,
                Score {
                    tempo_bpm: 120.0,
                    beats_per_bar: 4,
                    bars: 4,
                    stems,
                    phases: vec![Phase { name: "running".to_owned(), play }],
                    fade_beats: 2.0,
                    volume_db: -12.0,
                },
            );
            score_id
        })
        .collect();
    let long = cooked("vo/en/guide_greet.ogg");
    let mut voiced = VoiceLines { locale: "ja".to_owned(), lines: Vec::new() };
    for (n, take) in takes.iter().copied().chain([&long]).enumerate() {
        let (sound, cue) = (id(0x40 + n), id(0x80 + n));
        system.add_streamed_sound(sound, Arc::clone(take));
        system.add_cue(cue, line_cue(sound));
        let key = if n == takes.len() { "talk".to_owned() } else { format!("l{n}") };
        voiced.lines.push(VoiceLine { key, cue });
    }
    system.add_voice_lines(&voiced).unwrap();
    assert!(system.set_voice_language("ja"));
    (system, scores)
}

/// The keys `l0` to `l{count - 1}`, each asked once.
fn asking(count: usize) -> (Vec<String>, impl Fn(&[String]) -> Vec<LineRequest>) {
    let keys = (0..count).map(|n| format!("l{n}")).collect();
    let said = |keys: &[String]| {
        keys.iter().map(|key| LineRequest { line: LineKey::of(key), target: CueTarget::Flat }).collect()
    };
    (keys, said)
}

/// M6 U8b, after its review: lines holding every ring as a score is asked to start. The score never fails for want
/// of a ring: it waits, and the lowest-standing lines (the newest here, all alike) give it theirs, a long one going
/// virtual and a short one ending as a stolen voice does. It starts a few frames later, and no ring runs short.
#[test]
fn a_score_takes_its_rings_from_the_lowest_lines_holding_them() {
    let (short, long) = (cooked("vo/ja/perfect-dodge.ogg"), cooked("vo/en/guide_greet.ogg"));
    // Twenty-two long lines, then two short: the eight newest give way, the two short among them.
    let takes: Vec<&Arc<Sound>> =
        (0..MAX_STREAMS).map(|n| if n + 2 < MAX_STREAMS { &long } else { &short }).collect();
    let (mut system, scores) = preempting(1, &takes);
    let (keys, said) = asking(MAX_STREAMS);
    let mut out = Vec::new();
    play_frame(&mut system, None, &said(&keys), &mut out);
    play_frame(&mut system, None, &[], &mut out);
    assert_eq!(system.stats().streams.open as usize, MAX_STREAMS, "the lines hold every ring");
    let music = Some(MusicRequest { score: scores[0], phase: "running", instead: None });
    for _ in 0..6 {
        play_frame(&mut system, music, &[], &mut out);
    }
    let stats = system.stats();
    assert!(system.backend_mut().music_beats().is_some(), "the score plays");
    assert_eq!(stats.streams.open as usize, MAX_STREAMS, "its stems and the sixteen lines left");
    assert_eq!(
        (stats.voices_virtualized, stats.voices_stolen, stats.dropped_voice_limit),
        (6, 2, 0),
        "the six long lines of the eight newest wait, the two short end"
    );
    assert_eq!((stats.streams.underruns, stats.streams.skipped), (0, 0));
}

/// M6 U8b, after its review: a crossfade with lines holding every ring the first score leaves. The new score waits
/// for its rings while the old plays on, takes them from the lowest-standing lines, and starts; the lines given way
/// come back as the old score's fade ends and frees its own.
#[test]
fn a_crossfade_takes_its_rings_from_lines_and_they_come_back() {
    let long = cooked("vo/en/guide_greet.ogg");
    let lines = MAX_STREAMS - MAX_STEMS;
    let takes: Vec<&Arc<Sound>> = (0..lines).map(|_| &long).collect();
    let (mut system, scores) = preempting(2, &takes);
    let music = |score| Some(MusicRequest { score, phase: "running", instead: None });
    let mut out = Vec::new();
    for _ in 0..120 {
        play_frame(&mut system, music(scores[0]), &[], &mut out);
    }
    let old_beats = system.backend_mut().music_beats().expect("the first score plays");
    let (keys, said) = asking(lines);
    play_frame(&mut system, music(scores[0]), &said(&keys), &mut out);
    play_frame(&mut system, music(scores[0]), &[], &mut out);
    assert_eq!(
        system.stats().streams.open as usize,
        MAX_STREAMS,
        "a score and sixteen lines hold every ring"
    );
    for _ in 0..6 {
        play_frame(&mut system, music(scores[1]), &[], &mut out);
    }
    let beats = system.backend_mut().music_beats().expect("the second score plays");
    assert!(
        beats < 1.0 && old_beats > 3.0,
        "the second score's clock began again: {beats} beats, from {old_beats}"
    );
    let stats = system.stats();
    assert_eq!((stats.voices_virtualized, stats.voices_stolen, stats.dropped_voice_limit), (8, 0, 0));
    assert_eq!(stats.streams.open as usize, MAX_STREAMS, "two scores' stems and eight lines");
    // The first score's two beats of fade end: its rings free, and the eight lines come back.
    for _ in 0..90 {
        play_frame(&mut system, music(scores[1]), &[], &mut out);
    }
    let stats = system.stats();
    assert_eq!(stats.voices_revived, 8, "the lines given way came back");
    assert_eq!(stats.streams.open as usize, MAX_STREAMS, "the second score's stems and sixteen lines");
    assert_eq!((stats.streams.underruns, stats.streams.skipped), (0, 0));
}

/// M6 U8b, after its review: the conversation's line asked into a full pool, a score and lines holding every ring.
/// It's never dropped for want of one: it waits to start, its playhead with it, while the lowest-standing line gives
/// it its ring, and then speaks from its start.
#[test]
fn the_conversations_line_takes_a_ring_from_the_lowest_line() {
    let long = cooked("vo/en/guide_greet.ogg");
    let lines = MAX_STREAMS - MAX_STEMS;
    let takes: Vec<&Arc<Sound>> = (0..lines).map(|_| &long).collect();
    let (mut system, scores) = preempting(1, &takes);
    let music = Some(MusicRequest { score: scores[0], phase: "running", instead: None });
    let mut out = Vec::new();
    for _ in 0..30 {
        play_frame(&mut system, music, &[], &mut out);
    }
    let (keys, said) = asking(lines);
    play_frame(&mut system, music, &said(&keys), &mut out);
    play_frame(&mut system, music, &[], &mut out);
    assert_eq!(
        system.stats().streams.open as usize,
        MAX_STREAMS,
        "a score and sixteen lines hold every ring"
    );
    let talk = SpeechRequest { line: LineKey::of("talk"), serial: 1, target: CueTarget::Flat, held: false };
    play_frame_speaking(&mut system, music, &[], Some(talk), &mut out);
    let waiting = system.speaking().expect("the line waits to speak");
    assert_eq!(waiting.seconds, 0.0, "its playhead waits with it");
    for _ in 0..6 {
        play_frame_speaking(&mut system, music, &[], Some(talk), &mut out);
    }
    let speaking = system.speaking().expect("the line speaks");
    assert!(
        speaking.seconds > 0.0 && speaking.seconds < 0.15,
        "it speaks from its start: {}",
        speaking.seconds
    );
    let stats = system.stats();
    assert_eq!(
        (stats.voices_virtualized, stats.voices_stolen, stats.dropped_voice_limit),
        (1, 0, 0),
        "one line waits for it, and none is dropped"
    );
    assert_eq!(stats.streams.open as usize, MAX_STREAMS, "the score, fifteen lines and the conversation's");
    assert_eq!((stats.streams.underruns, stats.streams.skipped), (0, 0));
}

/// M6 U8b, after its review: a score's clock waits for its streamed stems' first frames, so its first beat comes with
/// its sound however late the worker is. With the worker held, the score readies and waits, its clock not started;
/// let go, it starts, and no stem runs short or skips.
#[test]
fn a_streamed_scores_first_beat_waits_for_its_stems_first_frames() {
    let (mut system, scores) = preempting(1, &[]);
    let music = Some(MusicRequest { score: scores[0], phase: "running", instead: None });
    let mut out = Vec::new();
    system.backend_mut().hold_streams(true);
    for _ in 0..10 {
        play_frame(&mut system, music, &[], &mut out);
    }
    assert_eq!(system.backend_mut().music_beats(), None, "the clock waits for the stems");
    assert_eq!(system.stats().streams.open as usize, MAX_STEMS, "the stems are open");
    system.backend_mut().hold_streams(false);
    for _ in 0..10 {
        play_frame(&mut system, music, &[], &mut out);
    }
    let beats = system.backend_mut().music_beats().expect("the score plays once its stems have frames");
    assert!(beats > 0.0 && beats < 0.5, "from its first beat: {beats}");
    let stats = system.stats();
    assert_eq!((stats.streams.underruns, stats.streams.skipped), (0, 0));
}

/// M6 U8b, after its second review: a line asked while a score waits for its rings is refused one. Four rings are
/// free and the score wants eight: asked on the score's frame, the short line takes none of the four, which stay the
/// score's, and is dropped; four lines give way for the rest, and the score starts. Without the rule the line would
/// start, the newest and so the lowest-standing, and be stolen straight back: (4, 1, 0), not (4, 0, 1).
#[test]
fn a_line_asked_while_a_score_waits_is_refused_a_ring() {
    let (short, long) = (cooked("vo/ja/perfect-dodge.ogg"), cooked("vo/en/guide_greet.ogg"));
    let held = MAX_STREAMS - 4;
    // Twenty long lines hold twenty rings, then a short line is asked on the score's frame.
    let takes: Vec<&Arc<Sound>> = (0..=held).map(|n| if n < held { &long } else { &short }).collect();
    let (mut system, scores) = preempting(1, &takes);
    let (keys, said) = asking(held + 1);
    let mut out = Vec::new();
    play_frame(&mut system, None, &said(&keys[..held]), &mut out);
    play_frame(&mut system, None, &[], &mut out);
    assert_eq!(system.stats().streams.open as usize, held, "the lines hold twenty rings, four free");
    let music = Some(MusicRequest { score: scores[0], phase: "running", instead: None });
    play_frame(&mut system, music, &said(&keys[held..]), &mut out);
    for _ in 0..6 {
        play_frame(&mut system, music, &[], &mut out);
    }
    assert!(system.backend_mut().music_beats().is_some(), "the score plays");
    let stats = system.stats();
    assert_eq!(
        (stats.voices_virtualized, stats.voices_stolen, stats.dropped_voice_limit),
        (4, 0, 1),
        "four lines give way, and the short line asked is dropped, not started and stolen"
    );
    assert_eq!(stats.streams.open as usize, MAX_STREAMS, "the score's eight stems and sixteen lines");
    assert_eq!((stats.streams.underruns, stats.streams.skipped), (0, 0));
}

/// M6 U8b, after its second review: the lines that give a score their rings are the lowest-standing, by priority
/// before age. The eight in the middle (`l8` to `l15`) are short and of a lower priority than the long ones either
/// side, so the eight that end are those: not the newest, which would have waited, nor the oldest.
#[test]
fn the_lines_that_give_way_are_the_lowest_by_priority() {
    let (short, long) = (cooked("vo/ja/perfect-dodge.ogg"), cooked("vo/en/guide_greet.ogg"));
    let low = MAX_STEMS..2 * MAX_STEMS;
    let takes: Vec<&Arc<Sound>> =
        (0..MAX_STREAMS).map(|n| if low.contains(&n) { &short } else { &long }).collect();
    let (mut system, scores) = preempting(1, &takes);
    let id = |n: usize| -> AssetId { format!("5c0e0000-0000-4000-8000-0000000002{n:02x}").parse().unwrap() };
    for n in (0..MAX_STREAMS).filter(|n| !low.contains(n)) {
        let cue = line_cue(id(0x40 + n));
        system.add_cue(id(0x80 + n), Cue { priority: cue.priority + 1, ..cue });
    }
    let (keys, said) = asking(MAX_STREAMS);
    let mut out = Vec::new();
    play_frame(&mut system, None, &said(&keys), &mut out);
    play_frame(&mut system, None, &[], &mut out);
    let music = Some(MusicRequest { score: scores[0], phase: "running", instead: None });
    for _ in 0..6 {
        play_frame(&mut system, music, &[], &mut out);
    }
    assert!(system.backend_mut().music_beats().is_some(), "the score plays");
    let stats = system.stats();
    assert_eq!(
        (stats.voices_virtualized, stats.voices_stolen),
        (0, 8),
        "the eight short lines of the lower priority end; by age the newest long ones would have waited"
    );
}

/// M6 U8b, after its second review: how long the real worker takes, on this Mac, from a score's stems opening to
/// every ring holding its first frames: the time a score's clock waits ([`AudioBackend::music_ready`]). The ward's
/// five stems, one worker, nothing settled for it. A Mac figure, under whatever load the machine has; a phone's is
/// owed with a device. It fails on no figure, since a loaded machine would fail it: ignored, as `costs.rs` is, and
/// run by hand with `--ignored --nocapture`, its profile stated with the figure.
#[test]
#[ignore = "prints the ward's stems' first fill: run it by hand"]
fn the_ward_stems_first_fill() {
    const RUNS: usize = 5;
    let folder = "audio/generated/music";
    let text = std::fs::read_to_string(content().join(folder).join("lantern.score.ron")).unwrap();
    let score = Score::from_document(&text).expect("the shipped score");
    let mut took = Vec::new();
    for _ in 0..RUNS {
        let mut backend = KiraBackend::<OfflineOutput>::new(RATE).unwrap();
        let stems: Vec<sapphire_audio::StemStart> = score
            .stems
            .iter()
            .map(|stem| {
                backend
                    .add_streamed_sound(stem.sound, cooked(&format!("{folder}/lantern_{}.ogg", stem.name)));
                sapphire_audio::StemStart { sound: stem.sound, gain_db: 0.0 }
            })
            .collect();
        let watch = sapphire_time::Stopwatch::start();
        backend.load_music(score.tempo_bpm, &stems, std::time::Duration::ZERO).expect("the stems open");
        while !backend.music_ready() {
            assert!(watch.elapsed() < std::time::Duration::from_secs(10), "the worker fills the rings");
            std::thread::yield_now();
        }
        took.push(watch.elapsed());
    }
    took.sort();
    println!("the ward's five stems, opening to every ring's first frames, {RUNS} runs: {took:?}");
}
