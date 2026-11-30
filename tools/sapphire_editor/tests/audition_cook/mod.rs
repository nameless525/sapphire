//! The audition's tests' content and cook (M6 U12a), shared by its kittests (`audition.rs`) and their script twins
//! (`scripts.rs`): a looped cue, `swell`, picking among three sounds that are one voice take (so any pick sounds the
//! same and a level is comparable across starts), with a volume curve on a parameter nothing in the game sets; the
//! shipped mix; and a score, `drone`, of one stem. The cook is this test's own pack, written as the cooker writes
//! one, by ID, and replaced whole through a rename as a cook replaces it, so the audition sees a cook made elsewhere.
#![allow(dead_code)]

use std::fs;
use std::net::{SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use sapphire_assets::cue::Cue;
use sapphire_assets::cue::SILENCE_DB;
use sapphire_assets::mix::{Mix, Snapshot, SnapshotBus, SnapshotDriver};
use sapphire_assets::pack::{Codec, PackAsset, write_pack};
use sapphire_assets::score::{Phase, Score, Segment, Stem};
use sapphire_assets::sound::{DecodedSound, Sound};
use sapphire_assets::{AssetId, AssetKind, MemoryPackSource};
use sapphire_audio::{
    AudioFrame, AudioSystem, CueRequest, CueRng, CueTarget, Emitter, EmitterId, Listener, MockBackend,
    VoiceCaps,
};
use sapphire_editor::cook::{CookRefusal, CookResult, Cooked, Runner, Running};
use sapphire_livelink::protocol::{
    AudioCounters, AudioReport, BusReport, DeviceStatus, ReplyBody, VoiceReport,
};
use sapphire_livelink::{LinkMode, LiveLink, LivePacks, Push};
use sapphire_math::Vec3;
use sapphire_time::Stopwatch;

pub const CUE_ID: &str = "0a0d1710-0000-4000-8000-000000000001";
pub const SCORE_ID: &str = "0a0d1710-0000-4000-8000-000000000002";
pub const SOUNDS: [AssetId; 3] = [
    AssetId::from_text("0a0d1710-0000-4000-8000-0000000000a1"),
    AssetId::from_text("0a0d1710-0000-4000-8000-0000000000a2"),
    AssetId::from_text("0a0d1710-0000-4000-8000-0000000000a3"),
];
/// The score's stem: the take again, a sound of the score's own, so it streams as a stem does (no effect shares it).
pub const STEM: AssetId = AssetId::from_text("0a0d1710-0000-4000-8000-0000000000a4");
/// A zone whose bed names the cue, when the cook has one (M6 U7, U12b).
const ZONE: AssetId = AssetId::from_text("0a0d1710-0000-4000-8000-0000000000c1");
/// A voice lines table naming the cue, when the cook has one.
const LINES: AssetId = AssetId::from_text("0a0d1710-0000-4000-8000-0000000000b1");

const MIX: &str = include_str!("../../../../content/audio/game.mix.ron");
const MIX_META: &str = include_str!("../../../../content/audio/game.mix.ron.meta");
/// A voice take of 3 s, with a mouth: long enough to stream as a line's.
pub const TAKE: &[u8] = include_bytes!("../../../../content/vo/en/guide_greet.ogg");
/// Drums, with energy well above 900 Hz: what `slow_motion`'s low-pass closes is heard on them.
pub const BRIGHT_TAKE: &[u8] = include_bytes!("../../../../content/audio/generated/music/lantern_drums.ogg");
/// Another take, for the same three sounds recooked.
pub const OTHER_TAKE: &[u8] = include_bytes!("../../../../content/vo/en/perfect-dodge.ogg");

/// The cue's document at `volume_db`, its curve on `swell` from `low` dB at 0 to 0 dB at 1, by default 1.
#[must_use]
pub fn cue_text(volume_db: f32, low: f32) -> String {
    let [a, b, c] = SOUNDS;
    format!(
        r#"// The audition's tests' cue: one take three times, looped, its volume following `swell`.
(
    type: "sapphire::assets::Cue",
    version: 4,
    data: (
        play: Random((of: [Sound("{a}"), Sound("{b}"), Sound("{c}")])),
        volume_db: ({volume_db:.1}, {volume_db:.1}),
        bus: Sfx,
        looped: true,
        curves: [
            (on: "swell", target: Volume, points: [(at: 0.0, value: {low:.1}), (at: 1.0, value: 0.0)], default: 1.0),
        ],
    ),
)
"#
    )
}

/// The score, at `volume_db` and `tempo_bpm`: one segment of one stem, [`STEM`], `running` playing it.
#[must_use]
pub fn score(volume_db: f32, tempo_bpm: f32) -> Score {
    score_on(STEM, volume_db, tempo_bpm)
}

/// [`score`] with its stem's sound `stem`: one of the cue's [`SOUNDS`] for a sound an effect and a stem share.
#[must_use]
pub fn score_on(stem: AssetId, volume_db: f32, tempo_bpm: f32) -> Score {
    Score {
        tempo_bpm,
        beats_per_bar: 4,
        segments: vec![Segment {
            name: "main".to_owned(),
            bars: 2,
            stems: vec![Stem { name: "pad".to_owned(), sound: stem, intensity: Vec::new() }],
        }],
        phases: vec![Phase {
            name: "running".to_owned(),
            segment: "main".to_owned(),
            play: vec!["pad".to_owned()],
        }],
        transitions: Vec::new(),
        intensity: None,
        fade_beats: 1.0,
        volume_db,
    }
}

/// The shipped mix, and one that doesn't build: a bus louder than any may be.
#[must_use]
pub fn mix(broken: bool) -> Mix {
    let mut mix = Mix::from_document(MIX).expect("the shipped mix");
    if broken {
        mix.buses[0].volume_db = f32::NAN;
        assert!(mix.check().is_err(), "it doesn't build");
    }
    mix
}

/// The mix desk's tests' own snapshot (M6 U12b): the effects bus 6 dB down and nothing else, so what it moves is its
/// offset alone.
pub const DESK_SNAPSHOT: &str = "desk";

/// The shipped mix with [`DESK_SNAPSHOT`] beside its own snapshots.
#[must_use]
pub fn desk_mix() -> Mix {
    let mut mix = mix(false);
    mix.snapshots.push(Snapshot {
        name: DESK_SNAPSHOT.to_owned(),
        priority: 5,
        attack: 0.02,
        release: 0.02,
        driver: SnapshotDriver::Asked,
        buses: vec![SnapshotBus {
            bus: "sfx".to_owned(),
            gain_db: -6.0,
            low_pass_hz: None,
            pitch: None,
            pause: false,
        }],
    });
    mix.check().expect("it builds");
    mix
}

/// What the game's mixer keeps of `count` starts of `cue` at once under `caps`, on the mock (M6 U3): each voice
/// kept, oldest first, real or virtual. What the desk's "what's playing" must list of a storm.
#[must_use]
pub fn kept(cue: &Cue, count: usize, caps: VoiceCaps) -> Vec<bool> {
    let id = AssetId::from_text(CUE_ID);
    let mut system = AudioSystem::new(MockBackend::new());
    let silence = DecodedSound { sample_rate: 48_000, channels: 1, samples: vec![0.0; 480] };
    for sound in cue.sounds() {
        system.add_sound(sound, &silence);
    }
    system.add_cue(id, cue.clone());
    system.set_voice_caps(caps);
    let emitter = EmitterId(1);
    let emitters = [Emitter::new(emitter, Vec3::new(0.0, 0.0, -1.0), false)];
    let asked = vec![CueRequest::new(id, CueTarget::On(emitter)); count];
    let frame = AudioFrame { emitters: &emitters, cues: &asked, ..AudioFrame::new(0.0, Listener::default()) };
    system.update(&frame, &mut CueRng::new(1));
    system.playing().map(|voice| voice.real).collect()
}

/// The content under `root` and its cook beside it.
#[derive(Clone, Debug)]
pub struct Audition {
    pub root: PathBuf,
    pub cook: PathBuf,
    pub cue: PathBuf,
    pub score: PathBuf,
}

impl Audition {
    /// The documents under `dir/content`, and an empty cook at `dir/cook`.
    #[must_use]
    pub fn new(dir: &Path) -> Self {
        let root = dir.join("content");
        let cook = dir.join("cook");
        fs::create_dir_all(root.join("a")).expect("its content");
        fs::create_dir_all(root.join("music")).expect("its music");
        fs::create_dir_all(&cook).expect("its cook");
        let cue = root.join("a/swell.cue.ron");
        fs::write(&cue, cue_text(-20.0, -12.0)).expect("the cue");
        fs::write(sidecar(&cue), sapphire_document::identity::sidecar_text(AssetId::from_text(CUE_ID), None))
            .expect("its sidecar");
        let score = root.join("music/drone.score.ron");
        fs::write(&score, "// The audition's tests' score: its cook is the test's own.\n")
            .expect("the score");
        fs::write(
            sidecar(&score),
            sapphire_document::identity::sidecar_text(AssetId::from_text(SCORE_ID), None),
        )
        .expect("its sidecar");
        fs::write(root.join("game.mix.ron"), MIX).expect("the mix");
        fs::write(root.join("game.mix.ron.meta"), MIX_META).expect("its sidecar");
        Self { root, cook, cue, score }
    }

    /// Cooks the cue's document as it is on disk, with `mix` and `score`, and a voice lines table naming the cue if
    /// `line`: the pack replaced whole, as a cook replaces it.
    pub fn cook(&self, mix: &Mix, score: &Score, line: bool) {
        self.cook_with_take(mix, score, line, TAKE);
    }

    /// [`Self::cook`], the three sounds cooked from `take`.
    pub fn cook_with_take(&self, mix: &Mix, score: &Score, line: bool, take: &[u8]) {
        self.cook_all(mix, score, line, take, false);
    }

    /// [`Self::cook`] with no voice lines table and a zone whose bed names the cue: the cue a zone's loop.
    pub fn cook_in_a_zone(&self, mix: &Mix, score: &Score) {
        self.cook_all(mix, score, false, TAKE, true);
    }

    fn cook_all(&self, mix: &Mix, score: &Score, line: bool, take: &[u8], zone: bool) {
        let cue = Cue::from_document(&fs::read_to_string(&self.cue).expect("the cue")).expect("it reads");
        let take = Sound::from_vorbis(take.to_vec()).and_then(Sound::with_mouth).expect("the take");
        let take = take.to_cooked().expect("cooked");
        let mut assets: Vec<PackAsset> = SOUNDS
            .iter()
            .chain([&STEM])
            .map(|&id| {
                PackAsset::encode(id, AssetKind::Sound, Codec::None, &take, Vec::new(), 1).expect("encoded")
            })
            .collect();
        let encode = |id: &str, kind, bytes: &[u8], dependencies| {
            PackAsset::encode(AssetId::from_text(id), kind, Codec::None, bytes, dependencies, 1)
                .expect("encoded")
        };
        assets.push(encode(CUE_ID, AssetKind::Cue, &cue.to_cooked().expect("cooked"), cue.sounds()));
        assets.push(encode(
            SCORE_ID,
            AssetKind::Score,
            &score.to_cooked().expect("cooked"),
            score.sounds().collect(),
        ));
        let mix_id =
            sapphire_editor::cooked::sidecar_id(&self.root.join("game.mix.ron")).expect("the mix's ID");
        assets.push(
            PackAsset::encode(
                mix_id,
                AssetKind::Mix,
                Codec::None,
                &mix.to_cooked().expect("cooked"),
                Vec::new(),
                1,
            )
            .expect("encoded"),
        );
        if line {
            let id = AssetId::from_text(CUE_ID);
            assets.push(
                PackAsset::encode(LINES, AssetKind::VoiceLines, Codec::None, &[0; 8], vec![id], 1)
                    .expect("encoded"),
            );
        }
        if zone {
            let cooked = bed_zone().to_cooked().expect("cooked");
            assets.push(
                PackAsset::encode(ZONE, AssetKind::Zone, Codec::None, &cooked, Vec::new(), 1)
                    .expect("encoded"),
            );
        }
        let pack = write_pack(assets).expect("a pack");
        let staged = self.cook.join("audio.spack.new");
        fs::write(&staged, pack).expect("written");
        fs::rename(staged, self.cook.join("audio.spack")).expect("in place");
    }

    /// The cue's ID.
    #[must_use]
    pub fn cue_id(&self) -> AssetId {
        AssetId::from_text(CUE_ID)
    }
}

/// A zone of nothing but a bed over it that plays the cue.
fn bed_zone() -> sapphire_zone::Zone {
    let document = sapphire_zone::ZoneDocument::from_ron(&format!(
        r#"(type: "sapphire::zone::ZoneDocument", version: 2, data: (
            grid: (cell_size: 32.0),
            spawners: [(name: "start", position: (1.0, 0.0, 1.0), spawns: "player")],
            sounds: Some((
                beds: [(name: "swell", position: (0.0, 4.0, 0.0), shape: Box(half_extents: (16.0, 4.0, 16.0)), edge: 4.0, cue: "{CUE_ID}")],
            )),
        ))"#
    ))
    .expect("parses");
    document.cook(sapphire_zone::ZoneGeometry::default()).expect("cooks")
}

/// The editor's cooker for these tests: each cook the editor asks for (a save's) is [`Audition::cook`] of the
/// documents as saved, with the shipped mix and the score at -12 dB, and lands at once.
#[derive(Debug)]
pub struct StandIn(pub Audition);

impl Runner for StandIn {
    fn reads(&self, _: &Path) -> bool {
        true
    }

    fn start(&mut self, _: bool) -> Result<Option<Box<dyn Running>>, CookRefusal> {
        self.0.cook(&mix(false), &score(-12.0, 120.0), false);
        Ok(Some(Box::new(Landed)))
    }
}

/// A stand-in's cook, landed.
#[derive(Debug)]
struct Landed;

impl Running for Landed {
    fn finish(&mut self, _: bool) -> Option<CookResult> {
        Some(Ok(Cooked { packs: vec!["audio".to_owned()], files: Vec::new() }))
    }
}

fn sidecar(path: &Path) -> PathBuf {
    sapphire_document::identity::sidecar_path(path)
}

/// What twenty starts of `cue` in one frame on `seed` pick, by the game's mixer on the mock: what the audition must
/// list.
#[must_use]
pub fn picks(cue: &Cue, seed: u64) -> Vec<Vec<AssetId>> {
    let id = AssetId::from_text(CUE_ID);
    let mut system = AudioSystem::new(MockBackend::new());
    let silence = DecodedSound { sample_rate: 48_000, channels: 1, samples: vec![0.0; 480] };
    for sound in cue.sounds() {
        system.add_sound(sound, &silence);
    }
    system.add_cue(id, cue.clone());
    let emitter = EmitterId(1);
    let emitters = [Emitter::new(emitter, Vec3::new(0.0, 0.0, -1.0), false)];
    let asked = [CueRequest::new(id, CueTarget::On(emitter)); 20];
    let frame = AudioFrame { emitters: &emitters, cues: &asked, ..AudioFrame::new(0.0, Listener::default()) };
    system.update(&frame, &mut CueRng::new(seed));
    let mut picks = vec![Vec::new(); 20];
    for start in system.started_cues() {
        picks[start.request] = start.sounds().to_vec();
    }
    picks
}

/// How far in `slow_motion` is on `audition`'s mixer, and the effects bus's low-pass cutoff and pitch as it bends
/// them.
#[must_use]
pub fn slow_motion_of(
    audition: &sapphire_editor::audition::Audition<sapphire_audio::OfflineOutput>,
) -> [f32; 3] {
    let mixer = audition.mixer().expect("open");
    let depth = mixer.snapshot_depth(sapphire_core::Name::new("slow_motion")).expect("the shipped mix's");
    let (low_pass, pitch) = mixer.bus_bend(sapphire_assets::cue::Bus::Sfx.index());
    [depth, low_pass, pitch]
}

/// Moves `audition` on a quarter second at a time, as the editor's frames do, rendering as it goes: `settle` seconds,
/// then `measure`, and how loud the second part plays. `clock` is the audition's clock, moved on with it.
pub fn music_level(
    audition: &mut sapphire_editor::audition::Audition<sapphire_audio::OfflineOutput>,
    clock: &mut f64,
    settle: f32,
    measure: f32,
) -> f32 {
    const STEP: f32 = 0.25;
    let skip = (settle / STEP).round() as usize;
    let mut heard = Vec::new();
    for step in 0..((settle + measure) / STEP).round() as usize {
        *clock += f64::from(STEP);
        audition.tick(*clock);
        let samples = audition.render((48_000.0 * STEP) as usize);
        if step >= skip {
            heard.extend(samples);
        }
    }
    level_db(&heard, 0)
}

/// How loud a take is over its length, in decibels.
#[must_use]
pub fn take_level_db(take: &[u8]) -> f32 {
    let decoded = Sound::from_vorbis(take.to_vec()).expect("the take").decode().expect("decoded");
    level_db(&decoded.samples, 0)
}

/// How bright interleaved stereo `samples` are: the level of each channel's step from one frame to the next, which
/// grows with the frequency, so a low-pass or a pitch bent down takes it well down.
#[must_use]
pub fn brightness_db(samples: &[f32]) -> f32 {
    let steps: Vec<f32> = samples.windows(3).map(|three| three[2] - three[0]).collect();
    level_db(&steps, 0)
}

/// The root of the mean square of `samples` past their first `skip`, in decibels.
#[must_use]
pub fn level_db(samples: &[f32], skip: usize) -> f32 {
    let samples = &samples[skip.min(samples.len())..];
    let power = samples.iter().map(|sample| sample * sample).sum::<f32>() / samples.len().max(1) as f32;
    10.0 * power.max(1e-20).log10()
}

/// A device's audio over live link, of the test's own on a real socket, answering as the sandbox answers.
pub struct Device {
    pub address: SocketAddr,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Device {
    /// A device playing one voice of the cue on its effects bus, at `sfx` dB RMS, 3 dB under its peak.
    #[must_use]
    pub fn start(cue: AssetId, sfx: f32) -> Self {
        let free = TcpListener::bind("127.0.0.1:0").expect("a port");
        let address = free.local_addr().expect("its address");
        drop(free);
        let started = Stopwatch::start();
        let link = loop {
            let packs = Arc::new(LivePacks::new(MemoryPackSource::new()));
            match LiveLink::start(LinkMode::Listen(address), packs) {
                Ok(link) => break link,
                Err(error) => {
                    assert!(started.elapsed() < Duration::from_secs(10), "no listener: {error}");
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
        };
        let report = AudioReport {
            playing: true,
            device: "running".to_owned(),
            counters: AudioCounters { voices: 1, mix_load: 0.01, ..AudioCounters::default() },
            buses: mix(false)
                .buses
                .iter()
                .map(|bus| {
                    let effects = bus.name == "sfx";
                    BusReport {
                        name: bus.name.clone(),
                        peak_db: Some(if effects { sfx + 3.0 } else { SILENCE_DB }),
                        rms_db: Some(if effects { sfx } else { SILENCE_DB }),
                    }
                })
                .collect(),
            snapshots: Vec::new(),
            voices: vec![VoiceReport {
                cue,
                sound: SOUNDS[0],
                bus: "sfx".to_owned(),
                real: true,
                priority: 128,
                gain_db: -20.0,
                occlusion: None,
                following: true,
            }],
        };
        let stop = Arc::new(AtomicBool::new(false));
        let thread = std::thread::spawn({
            let stop = Arc::clone(&stop);
            move || {
                while !stop.load(Ordering::Relaxed) {
                    while let Some(push) = link.poll() {
                        match push {
                            Push::Status { reply } => reply.reply(ReplyBody::Status(DeviceStatus::default())),
                            Push::Audio { reply } => reply.reply(ReplyBody::Audio(report.clone())),
                            _ => {}
                        }
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
        });
        Self { address, stop, thread: Some(thread) }
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
