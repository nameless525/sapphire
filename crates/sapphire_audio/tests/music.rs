//! Music and voice lines (M3 A1) through the real mixer, rendered with no device: where a phase change
//! lands in the samples, that the stems keep time with the clock that schedules it, and that the music
//! goes down under a line. The decisions are tested against the mock, in `src/music.rs`.

#![allow(clippy::print_stdout, reason = "the latencies are what the plan's note reports")]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use sapphire_assets::AssetId;
use sapphire_assets::cue::{Bus, Cue, CueNode, HitstopResponse};
use sapphire_assets::mix::{DuckFollow, DuckRule, DuckTarget, Mix};
use sapphire_assets::score::{Boundary, MAX_STEMS, Phase, Score, Segment, Stem, Transition};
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
            segments: vec![Segment {
                name: "main".to_owned(),
                bars: 1,
                stems: vec![
                    Stem { name: "click".to_owned(), sound: CLICK, intensity: Vec::new() },
                    Stem { name: "layer".to_owned(), sound: LAYER, intensity: Vec::new() },
                ],
            }],
            phases: vec![
                Phase {
                    name: "waiting".to_owned(),
                    segment: "main".to_owned(),
                    play: vec!["click".to_owned()],
                },
                Phase {
                    name: "running".to_owned(),
                    segment: "main".to_owned(),
                    play: vec!["click".to_owned(), "layer".to_owned()],
                },
            ],
            transitions: Vec::new(),
            intensity: None,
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

/// A phase asked part way through the last one's fade changes nothing before its own bar line: the fade under way ends
/// on time, and the next starts from there.
#[test]
fn a_phase_asked_mid_fade_lets_the_fade_finish_first() {
    let mut system = system(2.0);
    let mut out = Vec::new();
    play_until(&mut system, "waiting", &[], GAME_FRAME + BEAT, &mut out);
    let origin = first_beat(&out);
    // The layer fades in from beat 4 to beat 6. Asked out at beat 5, it goes from beat 8 to beat 10.
    play_until(&mut system, "running", &[], origin + BAR + BEAT, &mut out);
    play_until(&mut system, "waiting", &[], origin + 3 * BAR, &mut out);
    let level = |at: usize| -out[origin + at + 1] / 0.25;
    let (halfway, in_full) = (level(BAR + BEAT), level(BAR + 2 * BEAT + BUFFER));
    assert!(halfway > 0.01 && halfway < 0.1, "half way in, linear in decibels: {halfway}");
    assert!((in_full - 1.0).abs() < 0.01, "the fade in stopped at {in_full}");
    assert!((level(2 * BAR - BUFFER) - 1.0).abs() < 0.01, "{}", level(2 * BAR - BUFFER));
    let falling = level(2 * BAR + BEAT);
    assert!(falling > 0.01 && falling < 0.1, "half way out: {falling}");
    assert!(level(2 * BAR + 2 * BEAT + BUFFER) < 1e-3, "{}", level(2 * BAR + 2 * BEAT + BUFFER));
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
    // One segment, as version 2's one loop (M6 U9).
    let [segment] = &score.segments[..] else { panic!("the ward's score is one segment") };
    let stems: Vec<(AssetId, Arc<Sound>)> = segment
        .stems
        .iter()
        .map(|stem| (stem.sound, cooked(&format!("{folder}/lantern_{}.ogg", stem.name))))
        .collect();
    let beats = segment.bars * score.beats_per_bar;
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
                Stem { name: format!("s{n}"), sound, intensity: Vec::new() }
            })
            .collect();
        let score_id = id(0x80 + score);
        system.add_score(score_id, streamed_score(vec![stems]));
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

/// M6 Z3's open question: a streamed line starved of frames holds its place, and its playhead, which its mouth
/// reads, holds with it. With the worker held for over a second, past what its ring holds, the line sits
/// buffers out; once let go, it reads behind the same line never starved by what it sat out, within two buffers.
#[test]
fn a_starved_lines_playhead_holds_with_its_sound() {
    let take = cooked("vo/en/guide_greet.ogg");
    assert_eq!(Holding::of(&take, SoundUse::Line), Holding::Streamed, "the game streams it");
    let run = |starved: std::ops::Range<usize>| {
        let mut system = AudioSystem::new(KiraBackend::<OfflineOutput>::new(RATE).unwrap());
        system.add_streamed_sound(LINE, Arc::clone(&take));
        system.add_cue(LINE, line_cue(LINE));
        let lines = vec![VoiceLine { key: "greet".to_owned(), cue: LINE }];
        system.add_voice_lines(&VoiceLines { locale: "en".to_owned(), lines }).unwrap();
        assert!(system.set_voice_language("en"));
        let talk =
            SpeechRequest { line: LineKey::of("greet"), serial: 1, target: CueTarget::Flat, held: false };
        let mut out = Vec::new();
        for frame in 0..130 {
            system.backend_mut().hold_streams(starved.contains(&frame));
            play_frame_speaking(&mut system, None, &[], Some(talk), &mut out);
        }
        let speaking = system.speaking().expect("it speaks on");
        (speaking.seconds, system.stats().streams.underruns)
    };
    let (fed, none) = run(0..0);
    assert_eq!(none, 0);
    let (starved, underruns) = run(20..90);
    // A game frame renders in kira's buffers, the last of them short (800 frames: six of 128 and one of 32), and each
    // buffer sat out is one underrun: so a buffer sat out is a frame's share of its buffers.
    let per_buffer = GAME_FRAME as f32 / GAME_FRAME.div_ceil(BUFFER) as f32;
    let sat_out = underruns as f32 * per_buffer / RATE as f32;
    assert!(sat_out > 0.2, "it sat {underruns} buffers out");
    let behind = fed - starved;
    let buffer = BUFFER as f32 / RATE as f32;
    assert!(
        (behind - sat_out).abs() <= 2.0 * buffer,
        "the playhead is {behind:.4} s behind a fed line's where the sound sat {sat_out:.4} s out"
    );
}

/// A score of four-bar segments of `segments`' stems, fading two beats (M6 U8b): the first, `main`, played whole by
/// `running`, and each after it, `s{k}`, by its own phase, `moved{k}` (M6 U9), moving to it on the bar.
fn streamed_score(segments: Vec<Vec<Stem>>) -> Score {
    let name = |k: usize| if k == 0 { "main".to_owned() } else { format!("s{k}") };
    let phases = segments
        .iter()
        .enumerate()
        .map(|(k, stems)| Phase {
            name: if k == 0 { "running".to_owned() } else { format!("moved{k}") },
            segment: name(k),
            play: stems.iter().map(|stem| stem.name.clone()).collect(),
        })
        .collect();
    Score {
        tempo_bpm: 120.0,
        beats_per_bar: 4,
        segments: segments
            .into_iter()
            .enumerate()
            .map(|(k, stems)| Segment { name: name(k), bars: 4, stems })
            .collect(),
        phases,
        transitions: Vec::new(),
        intensity: None,
        fade_beats: 2.0,
        volume_db: -12.0,
    }
}

/// A mixer for the rings' preemption (M6 U8b): `scores` scores of [`MAX_STEMS`] streamed stems each, and a streamed
/// line `l{n}` for each of `takes`, its own cue and sound, plus a long line `talk` for the conversation.
fn preempting(
    scores: usize,
    takes: &[&Arc<Sound>],
) -> (AudioSystem<KiraBackend<OfflineOutput>>, Vec<AssetId>) {
    preempting_in(scores, 1, takes)
}

/// [`preempting`] with `segments` segments of [`MAX_STEMS`] streamed stems in each score (M6 U9).
fn preempting_in(
    scores: usize,
    segments: usize,
    takes: &[&Arc<Sound>],
) -> (AudioSystem<KiraBackend<OfflineOutput>>, Vec<AssetId>) {
    let id = |n: usize| -> AssetId { format!("5c0e0000-0000-4000-8000-0000000002{n:02x}").parse().unwrap() };
    let stem = cooked("audio/generated/music/lantern_pulse.ogg");
    let mut system = AudioSystem::new(KiraBackend::<OfflineOutput>::new(RATE).unwrap());
    let scores = (0..scores)
        .map(|score| {
            let stems: Vec<Vec<Stem>> = (0..segments)
                .map(|segment| {
                    (0..MAX_STEMS)
                        .map(|n| {
                            let sound = id((score * segments + segment) * MAX_STEMS + n);
                            system.add_streamed_sound(sound, Arc::clone(&stem));
                            Stem { name: format!("s{n}"), sound, intensity: Vec::new() }
                        })
                        .collect()
                })
                .collect();
            let score_id = id(0xf0 + score);
            system.add_score(score_id, streamed_score(stems));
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
    // Its playhead waits at its start, heard the output's latency later (M6 U15): not yet reaching the ear.
    let latency = system.output_latency().total().as_secs_f32();
    assert!((waiting.seconds + latency).abs() < 1e-6, "its playhead waits with it: {}", waiting.seconds);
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
        let stems: Vec<sapphire_audio::StemStart> = score.segments[0]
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

const MOVING: AssetId = AssetId::from_text("5c0e0000-0000-4000-8000-000000000002");
const LEVEL: AssetId = AssetId::from_text("5c0e0000-0000-4000-8000-0000000000c0");
const ENTRY: AssetId = AssetId::from_text("5c0e0000-0000-4000-8000-0000000000c1");
const STING: AssetId = AssetId::from_text("5c0e0000-0000-4000-8000-0000000000c2");
const STINGER: AssetId = AssetId::from_text("5c0e0000-0000-4000-8000-0000000000c3");

/// A cue playing `sound` once on the music bus, flat: a stinger (M6 U9).
fn stinger_cue(sound: AssetId) -> Cue {
    Cue {
        play: CueNode::one_of(vec![sound]),
        volume_db: [0.0, 0.0],
        pitch: [1.0, 1.0],
        attenuation: None,
        bus: Bus::Music,
        hitstop: HitstopResponse::Ignore,
        ..Cue::default()
    }
}

/// A score of two one-bar segments (M6 U9): `calm`'s one stem a steady negative level, which shows where its fade
/// runs, and `boss`'s a click on its first frame, which shows where it begins. `calm` moves to `boss` on `on`,
/// fading two beats, with the stinger if `stinger`: a beat of a steady positive level.
fn moving(on: Boundary, stinger: bool) -> AudioSystem<KiraBackend<OfflineOutput>> {
    let mut system = AudioSystem::new(KiraBackend::<OfflineOutput>::new(RATE).unwrap());
    let mono = |samples| DecodedSound { sample_rate: RATE, channels: 1, samples };
    let mut click = vec![0.0; BAR];
    click[0] = 0.5;
    system.add_sound(LEVEL, &mono(vec![-0.25; BAR]));
    system.add_sound(ENTRY, &mono(click));
    system.add_sound(STING, &mono(vec![0.125; BEAT]));
    system.add_cue(STINGER, stinger_cue(STING));
    let segment = |name: &str, sound| Segment {
        name: name.to_owned(),
        bars: 1,
        stems: vec![Stem { name: "stem".to_owned(), sound, intensity: Vec::new() }],
    };
    let phase =
        |name: &str| Phase { name: name.to_owned(), segment: name.to_owned(), play: vec!["stem".to_owned()] };
    system.add_score(
        MOVING,
        Score {
            tempo_bpm: 120.0,
            beats_per_bar: 4,
            segments: vec![segment("calm", LEVEL), segment("boss", ENTRY)],
            phases: vec![phase("calm"), phase("boss")],
            transitions: vec![Transition {
                from: "calm".to_owned(),
                to: "boss".to_owned(),
                on,
                stinger: stinger.then_some(STINGER),
                fade_beats: Some(2.0),
            }],
            intensity: None,
            fade_beats: 1.0,
            volume_db: 0.0,
        },
    );
    system
}

/// Plays `score`'s phases, each asked until its frame, keeping the left channel.
fn play_phases(
    system: &mut AudioSystem<KiraBackend<OfflineOutput>>,
    score: AssetId,
    phases: &[(&str, usize)],
) -> Vec<f32> {
    let mut out = Vec::new();
    for &(phase, until) in phases {
        while out.len() < until * 2 {
            play_frame(system, Some(MusicRequest { score, phase, instead: None }), &[], &mut out);
        }
    }
    out.iter().step_by(2).copied().collect()
}

/// Where `ours` first departs from `theirs`, bit for bit.
fn departs(ours: &[f32], theirs: &[f32]) -> Option<usize> {
    ours.iter().zip(theirs).position(|(ours, theirs)| ours.to_bits() != theirs.to_bits())
}

/// M6 U9, the row's done-when: a segment asked from another lands on the next line its transition names, a bar or a
/// beat of the segment playing. The new segment's first frame is on the line within the 128-frame buffer the line falls
/// in (to the frame here, where every line falls on a buffer's edge: a beat is 30 game frames, and each game frame's
/// render, 512 frames and then 288, starts a buffer), and its loop keeps its bars from there; the stems left fade from
/// the line, over the transition's two beats, as a phase's fade does, within the buffer its line falls in; and the
/// stinger's first frame is within that buffer of the line, measured against the same move with none.
#[test]
fn a_transition_lands_its_segment_and_its_stinger_on_its_line() {
    // Asked a quarter into the second beat: the next bar line is beat 4, the next beat line beat 2.
    let ask = GAME_FRAME + BEAT + BEAT / 4;
    let phases = [("calm", ask), ("boss", GAME_FRAME + 4 * BAR)];
    for (on, line_beats) in [(Boundary::Bar, 4), (Boundary::Beat, 2)] {
        let mut system = moving(on, true);
        let out = play_phases(&mut system, MOVING, &phases);
        let stats = system.stats();
        let without = play_phases(&mut moving(on, false), MOVING, &phases);
        let origin = without.iter().position(|&sample| sample < -0.1).expect("calm plays");
        assert!(origin <= GAME_FRAME + BUFFER, "the music took {origin} frames to start");
        let line = origin + line_beats * BEAT;

        // The click: the first frame above calm's level, on the line, then each of boss's bars on.
        let entered = (ask..without.len()).find(|&at| without[at] > 0.1).expect("boss plays");
        println!("{on:?}: boss's first frame {entered}, the line {line}");
        assert_eq!(entered, line, "boss began {} frames from its line", entered as i64 - line as i64);
        for bar in 1..3 {
            let at = line + bar * BAR;
            assert!(without[at] > 0.1, "boss's bar {bar} isn't at frame {at}: {}", without[at]);
        }

        // Calm's level, 1 whole, off the clicks: whole to the buffer before the line, a buffer into its fade
        // after it, still quiet halfway (linear in decibels), and gone after its two beats.
        let level = |at: usize| -without[at] / 0.25;
        assert!(
            (level(line - BUFFER - 1) - 1.0).abs() < 1e-4,
            "calm faded early: {}",
            level(line - BUFFER - 1)
        );
        assert!(level(line + 2 * BUFFER) < 0.999, "calm's fade began late: {}", level(line + 2 * BUFFER));
        let halfway = level(line + BEAT);
        assert!(halfway > 0.01 && halfway < 0.1, "a beat into its fade, calm is at {halfway}");
        let gone = level(line + 2 * BEAT + BUFFER);
        assert!(gone.abs() < 1e-3, "calm is still {gone} after its fade");

        // The stinger: where the two runs first differ, then a steady level over the music.
        let stung = departs(&out, &without).expect("the stinger sounds");
        let ms = (stung as f64 - line as f64) * 1e3 / f64::from(RATE);
        println!("{on:?}: the stinger's first frame {stung}, {ms:.2} ms from the line");
        assert!(stung.abs_diff(line) <= BUFFER, "the stinger began {stung}, the line being {line}");
        let over = out[stung + BEAT / 2] - without[stung + BEAT / 2];
        assert!(over > 0.05, "the stinger plays: {over} over the music");
        assert_eq!((stats.music_transitions, stats.music_stingers, stats.music_stingers_refused), (1, 1, 0));
    }
}

/// The ward's stems (M6 U9) in two segments: `calm`, the pad and the pulse, and `boss`, the drums, the bells and the
/// toll, or `lesser` without the toll. Calm moves to boss on the bar with a stinger; back on the beat, with none.
fn ward_moving(streamed: bool) -> AudioSystem<KiraBackend<OfflineOutput>> {
    let folder = "audio/generated/music";
    let text = std::fs::read_to_string(content().join(folder).join("lantern.score.ron")).unwrap();
    let ward = Score::from_document(&text).expect("the shipped score");
    let mut system = AudioSystem::new(KiraBackend::<OfflineOutput>::new(RATE).unwrap());
    for stem in &ward.segments[0].stems {
        let sound = cooked(&format!("{folder}/lantern_{}.ogg", stem.name));
        if streamed {
            system.add_streamed_sound(stem.sound, sound);
        } else {
            system.add_sound(stem.sound, &sound.decode().unwrap());
        }
    }
    system.add_sound(STING, &DecodedSound { sample_rate: RATE, channels: 1, samples: vec![0.125; BEAT] });
    system.add_cue(STINGER, stinger_cue(STING));
    let stems = |names: &[&str]| -> Vec<Stem> {
        let main = &ward.segments[0];
        names.iter().map(|&name| main.stems[main.stem(name).expect("the ward's stem")].clone()).collect()
    };
    let segments = vec![
        Segment { name: "calm".to_owned(), bars: 4, stems: stems(&["pad", "pulse"]) },
        Segment { name: "boss".to_owned(), bars: 4, stems: stems(&["drums", "bells", "toll"]) },
    ];
    let phase = |name: &str, segment: &str, play: &[&str]| Phase {
        name: name.to_owned(),
        segment: segment.to_owned(),
        play: play.iter().map(|&stem| stem.to_owned()).collect(),
    };
    let transition = |from: &str, to: &str, on, stinger| Transition {
        from: from.to_owned(),
        to: to.to_owned(),
        on,
        stinger,
        fade_beats: None,
    };
    system.add_score(
        MOVING,
        Score {
            segments,
            phases: vec![
                phase("calm", "calm", &["pad", "pulse"]),
                phase("boss", "boss", &["drums", "bells", "toll"]),
                phase("lesser", "boss", &["drums", "bells"]),
            ],
            transitions: vec![
                transition("calm", "boss", Boundary::Bar, Some(STINGER)),
                transition("boss", "calm", Boundary::Beat, None),
            ],
            intensity: None,
            ..ward
        },
    );
    system
}

/// The first frame of `sounds` above `floor`, their left channels.
fn first_above(sounds: &[&str], floor: f32) -> usize {
    sounds
        .iter()
        .map(|name| {
            let decoded = cooked(&format!("audio/generated/music/lantern_{name}.ogg")).decode().unwrap();
            let channels = usize::try_from(decoded.channels).unwrap();
            decoded.samples.iter().step_by(channels).position(|sample| sample.abs() > floor).unwrap()
        })
        .min()
        .unwrap()
}

/// M6 U9, the row's done-when, on streamed stems: the ward's own, moved from calm to boss on the bar and back on the
/// beat, play the decoded stems' samples bit for bit, so the lines above hold for streamed stems too. And on them,
/// what the toll adds, against the same moves into boss without it, begins on the bar line and no earlier.
#[test]
fn a_transition_plays_streamed_stems_as_decoded_ones() {
    // Calm from a beat and a quarter in, boss from the second bar line, calm again from a beat past boss's third
    // bar, for five bars more.
    let ask = GAME_FRAME + BEAT + BEAT / 4;
    let back = GAME_FRAME + 3 * BAR + BEAT;
    let phases = [("calm", ask), ("boss", back), ("calm", back + 5 * BAR)];
    let whole = play_phases(&mut ward_moving(false), MOVING, &phases);
    let mut streaming = ward_moving(true);
    let streamed = play_phases(&mut streaming, MOVING, &phases);
    let stats = streaming.stats();
    assert!(whole.iter().any(|sample| *sample != 0.0), "it plays");
    assert_eq!(departs(&streamed, &whole), None, "the streamed stems depart from the decoded at a sample");
    assert_eq!(
        (stats.music_transitions, stats.music_stingers, stats.streams.underruns, stats.streams.skipped),
        (2, 1, 0, 0)
    );

    // Calm's first frame is its clock's first, less where its stems first sound; the bar line is a bar on.
    let origin = streamed.iter().position(|&sample| sample != 0.0).expect("calm plays")
        - first_above(&["pad", "pulse"], 0.0);
    let line = origin + BAR;
    let lesser = [("calm", ask), ("lesser", back), ("calm", back + 5 * BAR)];
    let without_toll = play_phases(&mut ward_moving(true), MOVING, &lesser);
    let tolled = departs(&streamed, &without_toll).expect("the toll sounds");
    let (first, loud) = (first_above(&["toll"], 0.0), first_above(&["toll"], 1e-3));
    println!(
        "the toll heard from frame {tolled}, the bar line {line}; its first sample at {first}, loud at {loud}"
    );
    assert!(
        tolled >= line + first && tolled <= line + loud,
        "the toll began at {tolled}, its line being {line}"
    );
}

/// M6 U9, the row's done-when: a version 2 score plays as version 3's one segment does, sample for sample, the ward's
/// own read both ways through four phase changes.
#[test]
fn a_version_2_score_plays_as_its_one_segment() {
    let folder = "audio/generated/music";
    let text = std::fs::read_to_string(content().join(folder).join("lantern.score.ron")).unwrap();
    let v3 = Score::from_document(&text).expect("the shipped score");
    let stems: Vec<String> = v3.segments[0]
        .stems
        .iter()
        .map(|stem| format!("(name: \"{}\", sound: \"{}\")", stem.name, stem.sound))
        .collect();
    let phases: Vec<String> =
        v3.phases.iter().map(|phase| format!("(name: \"{}\", play: {:?})", phase.name, phase.play)).collect();
    let v2 = format!(
        "(type: \"sapphire::assets::Score\", version: 2, data: (tempo_bpm: {:?}, beats_per_bar: {}, bars: {}, \
         stems: [{}], phases: [{}], fade_beats: {:?}, volume_db: {:?}))",
        v3.tempo_bpm,
        v3.beats_per_bar,
        v3.segments[0].bars,
        stems.join(", "),
        phases.join(", "),
        v3.fade_beats,
        v3.volume_db
    );
    let v2 = Score::from_document(&v2).expect("version 2 reads");
    let render = |score: &Score| {
        let mut system = AudioSystem::new(KiraBackend::<OfflineOutput>::new(RATE).unwrap());
        for stem in &score.segments[0].stems {
            let sound = cooked(&format!("{folder}/lantern_{}.ogg", stem.name));
            system.add_sound(stem.sound, &sound.decode().unwrap());
        }
        system.add_score(MOVING, score.clone());
        let loop_frames = 4 * BAR;
        let phases = [
            ("waiting", GAME_FRAME + BEAT),
            ("running", loop_frames + BAR / 2),
            ("tolling", 2 * loop_frames),
            ("cleared", 2 * loop_frames + 3 * BAR),
            ("waiting", 3 * loop_frames),
        ];
        let out = play_phases(&mut system, MOVING, &phases);
        (out, system.stats().music_phase_changes)
    };
    let (read_2, changes) = render(&v2);
    let (read_3, _) = render(&v3);
    assert_eq!(changes, 4);
    assert!(read_3.iter().any(|sample| *sample != 0.0), "it plays");
    assert_eq!(departs(&read_2, &read_3), None, "version 2 departs from version 3's one segment at a sample");
}

/// M6 U9, the row's done-when: a transition holds no more rings than a crossfade, within the pool's 24. Eight lines
/// play while a score of two streamed segments moves from one to the other: its two segments and the lines hold every
/// ring until the segment left has faded. Then eight lines again, under a crossfade to a second score asked at once
/// to move too: its move waits for the first score's fade, so the music never holds three sets. No line gives way
/// and no ring runs short.
#[test]
fn a_transition_under_lines_and_a_crossfade_holds_within_the_rings() {
    let long = cooked("vo/en/guide_greet.ogg");
    let lines = MAX_STREAMS - 2 * MAX_STEMS;
    let takes: Vec<&Arc<Sound>> = (0..lines).map(|_| &long).collect();
    let (mut system, scores) = preempting_in(2, 2, &takes);
    let (keys, said) = asking(lines);
    let mut out = Vec::new();
    let mut most = 0;
    let mut frames = |system: &mut AudioSystem<KiraBackend<OfflineOutput>>,
                      score: AssetId,
                      phase: &str,
                      lines: &[LineRequest],
                      count: usize| {
        for frame in 0..count {
            let asked = if frame == 0 { lines } else { &[] };
            play_frame(system, Some(MusicRequest { score, phase, instead: None }), asked, &mut out);
            most = most.max(system.stats().streams.open as usize);
            assert!(most <= MAX_STREAMS, "{most} rings");
        }
    };
    frames(&mut system, scores[0], "running", &[], 30);
    frames(&mut system, scores[0], "running", &said(&keys), 2);
    frames(&mut system, scores[0], "moved1", &[], 6);
    assert_eq!(system.stats().streams.open as usize, MAX_STREAMS, "two segments and eight lines");
    // The bar line within two seconds, then two beats of fade: the segment left gives its rings back. Then the
    // lines end, a little over three seconds each.
    frames(&mut system, scores[0], "moved1", &[], 150);
    assert_eq!(system.stats().streams.open as usize, MAX_STEMS + lines, "the segment entered and the lines");
    frames(&mut system, scores[0], "moved1", &[], 90);
    assert_eq!(system.stats().music_transitions, 1);
    assert_eq!(system.stats().streams.open as usize, MAX_STEMS, "the segment entered alone");

    // The crossfade under eight lines, the second score asked to move as it starts.
    frames(&mut system, scores[0], "moved1", &said(&keys), 2);
    frames(&mut system, scores[1], "running", &[], 6);
    assert_eq!(system.stats().streams.open as usize, MAX_STREAMS, "two scores and eight lines");
    frames(&mut system, scores[1], "moved1", &[], 30);
    assert_eq!(system.stats().music_transitions, 1, "the move waits for the first score's fade");
    frames(&mut system, scores[1], "moved1", &[], 180);
    let stats = system.stats();
    println!(
        "a transition under eight lines, then under a crossfade: at most {most} rings; {} transitions",
        stats.music_transitions
    );
    assert_eq!(stats.music_transitions, 2, "the second score moved once the first had gone");
    assert_eq!((stats.voices_virtualized, stats.voices_stolen, stats.dropped_voice_limit), (0, 0, 0));
    assert_eq!((stats.streams.underruns, stats.streams.skipped), (0, 0));
    assert_eq!(most, MAX_STREAMS);
}

/// M6 U9, after its reviews: under eight lines, a crossfade asked once a transition is past its line waits for the
/// transition's left stems to end. On the frame after the one that ends them, the mixer not yet having stopped them,
/// as on a device whose callback hasn't come, the second score waiting for their rings takes none from a line: they
/// count as on their way back. Then, the second score stopped and the first started at once, the first's transition
/// waits for the stopped one's fade. No line gives way, and the rings stay within 24.
#[test]
fn a_crossfade_mid_transition_and_a_move_after_a_stop_hold_within_the_rings() {
    let long = cooked("vo/en/guide_greet.ogg");
    let lines = MAX_STREAMS - 2 * MAX_STEMS;
    let takes: Vec<&Arc<Sound>> = (0..lines).map(|_| &long).collect();
    let (mut system, scores) = preempting_in(2, 2, &takes);
    let (keys, said) = asking(lines);
    let mut out = Vec::new();
    let mut most = 0;
    let mut frames = |system: &mut AudioSystem<KiraBackend<OfflineOutput>>,
                      music: Option<(AssetId, &str)>,
                      lines: &[LineRequest],
                      count: usize| {
        for frame in 0..count {
            let asked = if frame == 0 { lines } else { &[] };
            let music = music.map(|(score, phase)| MusicRequest { score, phase, instead: None });
            play_frame(system, music, asked, &mut out);
            most = most.max(system.stats().streams.open as usize);
            assert!(most <= MAX_STREAMS, "{most} rings");
        }
    };
    let gave_way = |system: &mut AudioSystem<KiraBackend<OfflineOutput>>| {
        let stats = system.stats();
        (stats.voices_virtualized, stats.voices_stolen, stats.dropped_voice_limit)
    };
    frames(&mut system, Some((scores[0], "running")), &[], 30);
    frames(&mut system, Some((scores[0], "running")), &said(&keys), 2);
    frames(&mut system, Some((scores[0], "moved1")), &[], 6);
    assert_eq!(system.stats().streams.open as usize, MAX_STREAMS, "two segments and eight lines");
    // Past its bar line, beat 4, the second score is asked: the first's move plays out.
    while system.backend_mut().music_beats().is_none_or(|beats| beats < 4.2) {
        frames(&mut system, Some((scores[0], "moved1")), &[], 1);
    }
    let second = Some(MusicRequest { score: scores[1], phase: "running", instead: None });
    // Its left stems end on beat 6, two beats on: then two frames before the mixer renders.
    while system.backend_mut().music_beats().is_some_and(|beats| beats < 6.0) {
        frames(&mut system, Some((scores[1], "running")), &[], 1);
        assert_eq!(system.stats().streams.open as usize, MAX_STREAMS);
    }
    for _ in 0..2 {
        let frame = AudioFrame {
            music: second,
            ..AudioFrame::new(GAME_FRAME as f32 / RATE as f32, Listener::default())
        };
        system.update(&frame, &mut CueRng::new(1));
        assert_eq!(system.stats().streams.open as usize, MAX_STREAMS, "the left stems not yet stopped");
        assert_eq!(gave_way(&mut system), (0, 0, 0), "their rings are on their way back");
    }
    let _settled = system.backend_mut().settle_streams();
    let _rendered = system.backend_mut().output_mut().render(GAME_FRAME);
    frames(&mut system, Some((scores[1], "running")), &[], 10);
    let beats = system.backend_mut().music_beats().expect("the second score plays");
    assert!(beats < 1.0, "the second score's clock: {beats} beats");
    assert_eq!(system.stats().music_transitions, 1);
    assert_eq!(gave_way(&mut system), (0, 0, 0), "no line gave way to the crossfade");

    // The lines end and the first score's fade with them; eight more, then a stop, and the first score at once.
    frames(&mut system, Some((scores[1], "running")), &[], 120);
    assert_eq!(system.stats().streams.open as usize, MAX_STEMS, "the second score alone");
    frames(&mut system, Some((scores[1], "running")), &said(&keys), 2);
    frames(&mut system, None, &[], 1);
    frames(&mut system, Some((scores[0], "running")), &[], 3);
    frames(&mut system, Some((scores[0], "moved1")), &[], 40);
    assert_eq!(system.stats().music_transitions, 1, "the move waits for the stopped score's fade");
    assert_eq!(gave_way(&mut system), (0, 0, 0));
    frames(&mut system, Some((scores[0], "moved1")), &[], 150);
    let stats = system.stats();
    println!(
        "a crossfade mid-transition, then a move after a stop, under eight lines: at most {most} rings; {} transitions",
        stats.music_transitions
    );
    assert_eq!(stats.music_transitions, 2, "the move once the stopped score had gone");
    assert_eq!(gave_way(&mut system), (0, 0, 0), "no line gave way to the move");
    assert_eq!((stats.streams.underruns, stats.streams.skipped), (0, 0));
    assert_eq!(most, MAX_STREAMS);
}

/// A first score of two segments under eight streamed lines, asked to move on its bar line at beat 4 if `moving`, and
/// at frame 52 (beat 1.6) two updates with no render between, as on a device whose callback hasn't come, asking for
/// `then` (the second score, or the first's `running` again), then the first's `running` to the end, 300 frames in
/// all. Its output's left channel, and whether lines gave way at the two updates.
fn called_off(moving: bool, then: usize) -> (Vec<f32>, (u64, u64, u64), u64) {
    let long = cooked("vo/en/guide_greet.ogg");
    let lines = MAX_STREAMS - 2 * MAX_STEMS;
    let takes: Vec<&Arc<Sound>> = (0..lines).map(|_| &long).collect();
    let (mut system, scores) = preempting_in(2, 2, &takes);
    let (keys, said) = asking(lines);
    let mut out = Vec::new();
    let ask = |score: AssetId, phase| Some(MusicRequest { score, phase, instead: None });
    let first = |frame: usize| if moving && frame >= 32 { "moved1" } else { "running" };
    for frame in 0..52 {
        let asked = if frame == 30 { said(&keys) } else { Vec::new() };
        play_frame(&mut system, ask(scores[0], first(frame)), &asked, &mut out);
        assert!(system.stats().streams.open as usize <= MAX_STREAMS);
    }
    let phase = if then == 0 { first(52) } else { "running" };
    for _ in 0..2 {
        let frame = AudioFrame {
            music: ask(scores[then], phase),
            ..AudioFrame::new(GAME_FRAME as f32 / RATE as f32, Listener::default())
        };
        system.update(&frame, &mut CueRng::new(1));
    }
    let stats = system.stats();
    let gave_way = (stats.voices_virtualized, stats.voices_stolen, stats.dropped_voice_limit);
    let _settled = system.backend_mut().settle_streams();
    out.extend(system.backend_mut().output_mut().render(GAME_FRAME));
    for _ in 53..300 {
        play_frame(&mut system, ask(scores[0], "running"), &[], &mut out);
        assert!(system.stats().streams.open as usize <= MAX_STREAMS);
    }
    let transitions = system.stats().music_transitions;
    (out.iter().step_by(2).copied().collect(), gave_way, transitions)
}

/// M6 U9, after its line review: a transition entered and called off for another score before its line, under eight
/// streamed lines. The called-off stems' rings, stopped but not yet released by the mixer, count as on their way back,
/// so on the next frame, before a render, the other score asked again takes none from a line. Nothing of the
/// transition is heard: the first score asked back, its stems play on past the line, sample for sample as a run that
/// never moved, and the entered stems never begin.
#[test]
fn a_transition_called_off_before_its_line_takes_no_ring_and_is_never_heard() {
    let (moved, gave_way, transitions) = called_off(true, 1);
    assert_eq!(transitions, 1, "entered, then called off");
    assert_eq!(gave_way, (0, 0, 0), "the called-off stems' rings are on their way back");
    let (stayed, _, _) = called_off(false, 0);
    // The line, beat 4, is about frame 122 of 300.
    assert_eq!(moved.len(), stayed.len());
    assert_eq!(departs(&moved, &stayed), None, "the first score's stems as if it had never moved");
}

/// M6 U9, after its line review's second round: a second score of decoded stems starts on the frame after it calls
/// off the first's transition, before a render, and the conversation's line asks for a ring in the same frame, under
/// eight streamed lines. The called-off stems' rings, stopped but not yet released, still count as on their way back
/// once the second score plays, so the line waits for one and no other line gives way.
#[test]
fn a_ring_called_off_counts_once_the_next_score_plays() {
    let long = cooked("vo/en/guide_greet.ogg");
    let lines = MAX_STREAMS - 2 * MAX_STEMS;
    let takes: Vec<&Arc<Sound>> = (0..lines).map(|_| &long).collect();
    let (mut system, scores) = preempting_in(1, 2, &takes);
    let decoded: AssetId = "5c0e0000-0000-4000-8000-0000000003f0".parse().unwrap();
    system.add_sound(decoded, &DecodedSound { sample_rate: RATE, channels: 1, samples: vec![0.1; 4 * BAR] });
    let second: AssetId = "5c0e0000-0000-4000-8000-0000000003f1".parse().unwrap();
    system.add_score(
        second,
        streamed_score(vec![vec![Stem { name: "s0".to_owned(), sound: decoded, intensity: Vec::new() }]]),
    );
    let (keys, said) = asking(lines);
    let mut out = Vec::new();
    let first = |phase| Some(MusicRequest { score: scores[0], phase, instead: None });
    for frame in 0..38 {
        let asked = if frame == 30 { said(&keys) } else { Vec::new() };
        play_frame(&mut system, first(if frame < 32 { "running" } else { "moved1" }), &asked, &mut out);
    }
    assert_eq!(system.stats().music_transitions, 1, "entered, its line at beat 4");
    assert_eq!(system.stats().streams.open as usize, MAX_STREAMS, "two segments and eight lines");
    let talk = SpeechRequest { line: LineKey::of("talk"), serial: 1, target: CueTarget::Flat, held: false };
    let music = Some(MusicRequest { score: second, phase: "running", instead: None });
    for speech in [None, Some(talk)] {
        let frame = AudioFrame {
            music,
            speech,
            ..AudioFrame::new(GAME_FRAME as f32 / RATE as f32, Listener::default())
        };
        system.update(&frame, &mut CueRng::new(1));
    }
    assert_eq!(system.music_playing(), Some(second), "the second score started on the second update");
    let stats = system.stats();
    assert_eq!(stats.music_transitions, 1);
    assert_eq!(
        (stats.voices_virtualized, stats.voices_stolen, stats.dropped_voice_limit),
        (0, 0, 0),
        "the called-off rings are on their way back"
    );
    let _settled = system.backend_mut().settle_streams();
    out.extend(system.backend_mut().output_mut().render(GAME_FRAME));
    for _ in 0..10 {
        play_frame_speaking(&mut system, music, &[], Some(talk), &mut out);
    }
    let stats = system.stats();
    assert!(system.speaking().is_some_and(|line| line.seconds > 0.0), "the line speaks");
    assert_eq!((stats.voices_virtualized, stats.voices_stolen, stats.dropped_voice_limit), (0, 0, 0));
    assert!(stats.streams.open as usize <= MAX_STREAMS);
}
