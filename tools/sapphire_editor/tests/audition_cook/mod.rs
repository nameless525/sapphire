//! The audition's tests' content and cook (M6 U12a), shared by its kittests (`audition.rs`) and their script twins
//! (`scripts.rs`): a looped cue, `swell`, picking among three sounds that are one voice take (so any pick sounds the
//! same and a level is comparable across starts), with a volume curve on a parameter nothing in the game sets; the
//! shipped mix; and a score, `drone`, of one stem. The cook is this test's own pack, written as the cooker writes
//! one, by ID, and replaced whole through a rename as a cook replaces it, so the audition sees a cook made elsewhere.
#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};

use sapphire_assets::cue::Cue;
use sapphire_assets::mix::Mix;
use sapphire_assets::pack::{Codec, PackAsset, write_pack};
use sapphire_assets::score::{Phase, Score, Segment, Stem};
use sapphire_assets::sound::{DecodedSound, Sound};
use sapphire_assets::{AssetId, AssetKind};
use sapphire_audio::{
    AudioFrame, AudioSystem, CueRequest, CueRng, CueTarget, Emitter, EmitterId, Listener, MockBackend,
};
use sapphire_editor::cook::{CookRefusal, CookResult, Cooked, Runner, Running};
use sapphire_math::Vec3;

pub const CUE_ID: &str = "0a0d1710-0000-4000-8000-000000000001";
pub const SCORE_ID: &str = "0a0d1710-0000-4000-8000-000000000002";
pub const SOUNDS: [AssetId; 3] = [
    AssetId::from_text("0a0d1710-0000-4000-8000-0000000000a1"),
    AssetId::from_text("0a0d1710-0000-4000-8000-0000000000a2"),
    AssetId::from_text("0a0d1710-0000-4000-8000-0000000000a3"),
];
/// A voice lines table naming the cue, when the cook has one.
const LINES: AssetId = AssetId::from_text("0a0d1710-0000-4000-8000-0000000000b1");

const MIX: &str = include_str!("../../../../content/audio/game.mix.ron");
const MIX_META: &str = include_str!("../../../../content/audio/game.mix.ron.meta");
/// A voice take of 3 s, with a mouth: long enough to stream as a line's.
pub const TAKE: &[u8] = include_bytes!("../../../../content/vo/en/guide_greet.ogg");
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

/// The score, at `volume_db` and `tempo_bpm`: one segment of one stem, the take, `running` playing it.
#[must_use]
pub fn score(volume_db: f32, tempo_bpm: f32) -> Score {
    Score {
        tempo_bpm,
        beats_per_bar: 4,
        segments: vec![Segment {
            name: "main".to_owned(),
            bars: 2,
            stems: vec![Stem { name: "pad".to_owned(), sound: SOUNDS[0], intensity: Vec::new() }],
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
        let cue = Cue::from_document(&fs::read_to_string(&self.cue).expect("the cue")).expect("it reads");
        let take = Sound::from_vorbis(take.to_vec()).and_then(Sound::with_mouth).expect("the take");
        let take = take.to_cooked().expect("cooked");
        let mut assets: Vec<PackAsset> = SOUNDS
            .iter()
            .map(|&id| {
                PackAsset::encode(id, AssetKind::Sound, Codec::None, &take, Vec::new(), 1).expect("encoded")
            })
            .collect();
        let encode = |id: &str, kind, bytes: &[u8], dependencies| {
            PackAsset::encode(AssetId::from_text(id), kind, Codec::None, bytes, dependencies, 1)
                .expect("encoded")
        };
        assets.push(encode(CUE_ID, AssetKind::Cue, &cue.to_cooked().expect("cooked"), cue.sounds()));
        assets.push(encode(SCORE_ID, AssetKind::Score, &score.to_cooked().expect("cooked"), vec![SOUNDS[0]]));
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

/// The root of the mean square of `samples` past their first `skip`, in decibels.
#[must_use]
pub fn level_db(samples: &[f32], skip: usize) -> f32 {
    let samples = &samples[skip.min(samples.len())..];
    let power = samples.iter().map(|sample| sample * sample).sum::<f32>() / samples.len().max(1) as f32;
    10.0 * power.max(1e-20).log10()
}
