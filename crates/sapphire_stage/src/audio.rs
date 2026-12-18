//! The real audio device: the sandbox's `--cue <name>` plays a cue at the character (M2 E1, spec §5.15), and
//! a fight plays what its table asks (M2 E3, `game_combat`'s `cues`).
//!
//! A [`DeviceAudio`] is made only when an app asks. Without one, the app mounts no audio pack, starts no audio
//! thread and opens no device. The offscreen modes refuse `--cue` (but `--offscreen --offline-audio`, which mixes it
//! through [`OfflineAudio`] with no device, M6 U12b) and never make one for `--cues`, and
//! [`stayed_shut`] holds capture and bench to it at the end of every run, golden scenes included: CI's
//! runners have no sound. A bench of a fight with `--cues` measures the real mixer through
//! [`OfflineAudio`], which has no device to open.
//!
//! A device that isn't there or goes away is a logged state of the mixer, never a failure, and so is
//! an OS that won't set up its audio session: the app runs on in silence. A cue that can't load is
//! the run's failure: it was asked for by name.
//!
//! Slow motion (`Space`) bends and darkens what's playing, and hitstop (`H`) freezes `--cue swing`,
//! both through the scene's own clocks ([`Scene::sound`](crate::scene::Scene::sound)). A sound
//! recooked while the app runs isn't picked up by hot reload: the mixer holds what was decoded at startup. In `dev`
//! builds a pack pushed over live link is (M6 U12b, `live`): each cue, sound and score whose cooked bytes it changed
//! is added to the mixer again, and live link reads the mixer's figures for a tool's mix desk.
//!
//! **What streams** (M6 U8b): a score's stems and the voice lines' sounds are handed to the mixer as their cooked
//! files, never decoded, and each voice of one streams it through the audio-IO worker's rings; an effect's sound is
//! decoded whole on the warm-up pool, as every sound was before. [`Holding::of`](sapphire_audio::Holding::of) is the
//! rule (a sound under a second, or a loop whose lead-in a phone couldn't decode at a seam, is held whole too), and
//! each stem's and line's choice is logged at load, by the use [`SoundUses`] gives it (an effect wins wherever a
//! sound is also a line's or a stem's). The cooked bytes are a copy out of the asset server, which then lets its own
//! go so one copy is resident, shared by an `Arc` between the mixer and each stream playing them, so a pack unmounted
//! or deleted under them changes nothing that plays; to let a sound go, its voices are stopped and it's removed from
//! the mixer, and the last stream's `Arc` goes with its ring.
//!
//! A fight's table can name a score and voice lines (M3 A1, [`ShowSounds`]): the score follows the
//! fight's phase ([`CueSounds::music_phase`]), or a boss's named phase where the score has one of that name
//! (M3 Z5a, [`CueSounds::boss_phase`]), and the lines are spoken in the voice language
//! ([`DeviceAudio::set_voice_language`]), which starts as `LocaleSettings`' default and is the
//! player's to change, apart from the text's. A line that language lacks is spoken in
//! [`BASE_VOICE_LANGUAGE`], and one neither has is its caption alone (M6 U13a): `AudioStats`' `lines_in_base`
//! and `lines_missing` count each, in the stats line and the overlay. A line whose cue won't load or whose take won't
//! decode is left out of its table and falls back alone, counted in `lines_unloaded` (M6 Z3); an effect's that won't
//! is an error.
//!
//! A conversation's line with a voice (M5 C6) comes as [`CueSounds::speech`]: the mixer starts it, holds it
//! through a pause and cuts it at the next line, and [`DeviceAudio::said`] reads the sound's cooked mouth
//! curve at the voice's playhead, which the mixer's caller counts in real seconds, as it's heard (M6 U15): where
//! the playhead was the output's latency ago, the master's look-ahead, the device's own as its callbacks say and the
//! player's audio delay ([`DeviceAudio::set_output_delay`]), all in the `audio stats` line. With no device there's
//! no voice, and so no mouth: a face never moves to a line nobody can hear played. A caption isn't delayed: it's up
//! from the line's asking for longer than any latency. Both say what they heard in a frame as one [`Heard`]: that
//! mouth, and the fight's lines the update started with how long each plays (M6 U14), which a caption lasts.
//!
//! On Android the game takes no audio focus (M6 U15): it mixes with the player's own music, as iOS's ambient
//! session does, and a call, from its ring to its end, suspends it as iOS's interruption does
//! (`Platform::audio_interrupted`).
//!
//! Everything plays through the game's mix (M6 U2, [`ShowSounds::mix`]; `--cue` the shipped one): its slow
//! motion follows the world's clock, its ducking rules follow the voice lines' mouth curves, and a paused game
//! asks for its `pause` snapshot ([`CueSounds::paused`]).
//!
//! The device plays through the output profile of where it's heard (M6 U10, [`output_profile`]): `Home` at a
//! desktop, `Portable` on a phone, each at its loudness, and through the player's [`DynamicRange`].
//!
//! A voice on an emitter behind a block is closed by the mix's occlusion curve (M6 U6, [`occlusion`]): after the
//! frame's fixed steps, each audible emitter's occlusion is measured, by the zone's rooms or by a budgeted ray
//! through the fight's collision world ([`CueSounds::scenery`]) that the simulation's per-step tally never
//! counts, and the mixer closes its voices toward it. The counts are [`AudioStats::occlusion`]'s.
//!
//! A zone on stage plays its ambience (M6 U7, [`ambience`]): its emitters, beds and scatterers chosen each frame by
//! the hour, the weather and where the listener stands, and the frame's parameters set from the hour, the ground's
//! wetness, the weather's audio and the listener's room, which its cues' curves read. An app loads the zone's cues
//! with the rest ([`ShowSounds::ambience`]); a sound whose cue it didn't load takes no place and plays nothing. The
//! frame's parameters are set on every frame, whether the zone has sounds or not. The counts are
//! [`AudioStats::ambience`]'s.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use sapphire_assets::AssetId;
use sapphire_assets::cue::Cue;
use sapphire_assets::mix::{Mix, OutputProfile};
use sapphire_assets::mouth::{MouthCurve, MouthSample};
use sapphire_assets::score::Score;
use sapphire_assets::sound::{DecodedSound, Sound};
use sapphire_assets::voice::VoiceLines;
use sapphire_audio::{
    AudioBackend, AudioFrame, AudioStats, AudioSystem, CpalOutput, CueRequest, CueRng, CueTarget, Emitter,
    EmitterId, FrameParameters, HeardLine, Holding, KiraBackend, LineRequest, Listener, MusicRequest,
    OfflineOutput, PAUSE_SNAPSHOT, Room, Rooms, SoundUse, SoundUses, SpeechRequest, UsedBy, VoiceCaps,
};
pub use sapphire_audio::{DynamicRange, MAX_OUTPUT_DELAY, Volumes};
use sapphire_core::Name;
use sapphire_core::target::FormFactor;
use sapphire_loc::LocaleSettings;
use sapphire_math::Vec3;
use sapphire_physics::PhysicsWorld;
use sapphire_platform::{AppInitError, Platform};
use sapphire_render::Renderer;
use sapphire_render::quality::TierId;
use sapphire_rhi::GpuContext;
use sapphire_time::Stopwatch;
use sapphire_world::weather::WeatherAudio;
use sapphire_world::weather::lightning::{MAX_THUNDERS, Thunder};
use sapphire_zone::CookedZoneSounds;

use crate::LOG_TARGET;
use crate::content::{BASE_VOICE_LANGUAGE, Content, VoiceResidency};
use crate::scene::Scene;

pub mod ambience;
#[cfg(feature = "dev")]
pub mod live;
pub mod occlusion;

pub use ambience::{AMBIENCE_FADE, AMBIENCE_STREAMS, MAX_HEARD};
use ambience::{Ambience, Hearing, MixerKnows};
pub use occlusion::occlusion_rays;
use occlusion::{Measure, Occlusion, heard_or_asked};

/// The cues `--cue` can name, by their sidecars' IDs in `content/audio/`. A game names cues in its
/// own data; a test holds this table to the sidecars.
const CUES: [(&str, AssetId); 3] = [
    ("click", AssetId::from_text("8aaaae94-35ae-4195-a7d4-f5d648ff401c")),
    ("hit", AssetId::from_text("16e787b3-260f-4873-a443-40c8c52ef5c2")),
    ("swing", AssetId::from_text("e595fa42-bdd3-4e6e-845c-52684b76f8ed")),
];

/// The weather's thunder (M6 W8b), `content/audio/ambience/thunder.cue.ron`, by its sidecar's ID: the cue each
/// lightning strike's thunder plays at its strike's place, its strike's distance behind it, heard by the cue's
/// attenuation over that distance. A stage whose weather may strike loads it among the ambience's cues
/// ([`Scene::ambience_cues`](crate::scene::Scene::ambience_cues)); a test holds this to the sidecar.
pub const THUNDER_CUE: AssetId = AssetId::from_text("5d0f3a8e-2c71-4b9a-9e64-7a1c3b52d8f0");

/// The shipped mix, `content/audio/game.mix.ron`, by its sidecar's ID: what `--cue` plays through. A game
/// names its mix in its cue table; a test holds this to the sidecar.
const SHIPPED_MIX: AssetId = AssetId::from_text("9786340a-c6ae-4ffb-b3cb-8ec5220b9fb3");

/// The snapshots a paused game asks for.
const PAUSED: [Name; 1] = [PAUSE_SNAPSHOT];

/// The parameters the game sets for its cues, by name (M6 U12a): a cue's curve, blend or switch reading a name none
/// of these is hears its default, which the editor's audio pane flags as nothing setting it, since a misspelled name
/// is silent otherwise. A footstep's [`SURFACE`](sapphire_audio::SURFACE), from the ground its clip's foot lands on
/// (M6 A6), is the one so far; a zone's ambience (U7) adds what it sets from the weather here as it sets it. A
/// score's intensity is the score's own name for a frame parameter, so it isn't one of these.
pub const GAME_PARAMETERS: &[&str] = &["surface"];

/// What a fight or whatever else fires sounds asks of the audio system this frame.
#[derive(Clone, Copy, Debug)]
pub struct CueSounds<'a> {
    pub requests: &'a [CueRequest],
    /// Voice lines, by key, spoken in the voice language.
    pub lines: &'a [LineRequest],
    /// The line a conversation says now, if it has a voice (M5 C6).
    pub speech: Option<SpeechRequest>,
    pub emitters: &'a [Emitter],
    /// The controlled actor, whose own sounds still take a ray across an open doorway.
    pub controlled: Option<EmitterId>,
    /// The world clock's speed where they fire, which a slow motion turns down.
    pub world_time_scale: f32,
    /// A new fight began this frame, so what the last one left playing ends before these start.
    pub started_over: bool,
    /// The phase the fight's score plays, by name: none, and the music fades out.
    pub music_phase: Option<&'a str>,
    /// The named phase of a boss in the fight (M3 Z5a), which the score plays in place of [`RUNNING`] if it has
    /// a phase of that name. With any other `music_phase`, a game flow's `waiting` or `cleared` among them, it
    /// isn't heard.
    pub boss_phase: Option<Name>,
    /// The game is paused (M6 U2): the mix's `pause` snapshot holds the world's sounds where they are.
    pub paused: bool,
    /// The fight's collision world (M6 U6), read after the frame's steps: what occlusion's rays meet, its static
    /// scenery alone. None closes nothing by a ray; rooms still do.
    pub scenery: Option<&'a PhysicsWorld>,
    /// The game's parameters this frame (M6 U4b), passed to the mixer as they are: what voices' curves read, and the
    /// parameter the score's stems follow (M6 U9, the score's `intensity`). The fight sets none yet.
    pub parameters: FrameParameters,
}

impl CueSounds<'_> {
    /// Nothing: there's no fight.
    pub const NONE: CueSounds<'static> = CueSounds {
        requests: &[],
        lines: &[],
        speech: None,
        emitters: &[],
        controlled: Some(CHARACTER),
        world_time_scale: 1.0,
        started_over: false,
        music_phase: None,
        boss_phase: None,
        paused: false,
        scenery: None,
        parameters: FrameParameters::NONE,
    };

    /// The snapshots these ask the mix for by name.
    fn snapshots(&self) -> &'static [Name] {
        if self.paused { &PAUSED } else { &[] }
    }
}

/// The phase a fight's score plays while any of its encounters runs: the one a boss's phase can stand in for.
pub const RUNNING: &str = "running";

/// What an app loads for a fight's sound: the cues its table plays, and the score, voice lines and mix it
/// names.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShowSounds {
    pub cues: Vec<AssetId>,
    pub score: Option<AssetId>,
    /// One `VoiceLines` a language.
    pub voices: Vec<AssetId>,
    /// The mix everything plays through (M6 U2): none, and the plain one, five categories and nothing else.
    pub mix: Option<AssetId>,
    /// The cues of the zone's ambience it plays in (M6 U7, [`Scene::ambience_cues`](crate::scene::Scene::ambience_cues)):
    /// a looped one's sounds stream by U8b's rule, as a loop, and a scatterer's one-shot's are an effect's.
    pub ambience: Vec<AssetId>,
}

/// What a conversation's line says this frame (M5 C6): its sound's mouth curve at the voice's playhead as it's heard,
/// the output's latency behind the mixer (M6 U15).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Said {
    /// The [`SpeechRequest::serial`] that asked for the line.
    pub serial: u64,
    pub mouth: MouthSample,
}

/// What a frame's audio heard (M6 U14): the conversation's line's mouth ([`Said`]), and the fight's voice lines its
/// update started, each with how long it plays ([`HeardLine`]). [`Heard::NOTHING`] with no audio: every mouth
/// shut, and every caption up for the time a line nobody hears is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Heard<'a> {
    pub said: Option<Said>,
    pub lines: &'a [HeardLine],
}

impl Heard<'_> {
    /// No audio.
    pub const NOTHING: Heard<'static> = Heard { said: None, lines: &[] };
}

/// What `system`'s conversation line says now, if it's saying one, by the mouth curves the system holds: shut until
/// its first frame is heard, and heard on past its voice's end for the latency. Allocates nothing.
fn said<B: AudioBackend>(system: &AudioSystem<B>) -> Option<Said> {
    let speaking = system.speaking()?;
    let curve = system.mouth(speaking.sound)?;
    Some(Said { serial: speaking.serial, mouth: curve.at(speaking.seconds) })
}

/// The emitter cues play on: the scene's character.
const CHARACTER: EmitterId = EmitterId(0);

/// Seconds between stats lines.
const REPORT_EVERY: f32 = 2.0;

/// The picks' seed: every run plays the same sequence, which is all a test bed wants.
const CUE_SEED: u64 = 0x5EED;

/// The zone's ambience's picks' seed (M6 U7): a stream of its own, so whatever it asks, refused or not, moves none of
/// the fight's picks.
const AMBIENCE_SEED: u64 = 0xA7B1_E5CE;

/// `--cue <name> [--cue-repeat <seconds>]`.
#[derive(Clone, Debug, PartialEq)]
pub struct CueOption {
    pub id: AssetId,
    /// Seconds between plays; once, without it.
    pub repeat: Option<f32>,
}

/// The cue `--cue` named, or an error listing the names it knows.
pub fn named_cue(name: &str) -> Result<AssetId, String> {
    let found = CUES.iter().find(|(known, _)| *known == name);
    found.map(|&(_, id)| id).ok_or_else(|| {
        let names = CUES.map(|(known, _)| known).join(", ");
        format!("--cue expects one of {names}, got {name:?}")
    })
}

/// What the audio system hears of the scene this frame.
#[derive(Clone, Debug)]
pub struct SceneSound {
    pub(crate) listener: Listener,
    /// The world clock's speed.
    pub(crate) world_time_scale: f32,
    /// Where the character stands.
    pub(crate) character: Vec3,
    /// Whether the character's clock is held by hitstop.
    pub(crate) hitstop: bool,
    /// The quality tier, whose [`voice_caps`] and [`reverb_slots`] the mixer keeps to (M6 U3, U5).
    pub(crate) tier: TierId,
    /// The rooms of the zone on stage (M6 U5), in its space, if one is.
    pub(crate) rooms: Option<Arc<[Room]>>,
    /// Where the zone's origin lies in the world.
    pub(crate) rooms_origin: Vec3,
    /// The weather's audio parameters this frame (M6 Y3): its states' precipitation, wind and thunder, and the
    /// air's speed and gust at the listener, from the frame's wind field. The zone's ambience (M6 U7) sets them
    /// on the frame's parameters, which its cues' curves read.
    pub(crate) weather: WeatherAudio,
    /// The ambience of the zone on stage (M6 U7), in its space, if one is: what [`ambience`] plays.
    pub(crate) ambience: Option<Arc<CookedZoneSounds>>,
    /// The hour of the last frame written, 0 up to 24.
    pub(crate) hour: f32,
    /// How wet the ground was in the last frame written (M6 Y2), as it showed it.
    pub(crate) wetness: f32,
    /// The world's clock in the last frame written, in seconds: what the ambience's scatterers fall by.
    pub(crate) seconds: f64,
    /// The weather's thunders due in the last frame written (M6 W8b): [`THUNDER_CUE`] at each one's place.
    pub(crate) thunders: [Option<Thunder>; MAX_THUNDERS],
}

impl SceneSound {
    /// The weather's audio parameters this frame (M6 Y3), which the zone's ambience (M6 U7) sets on the frame.
    #[must_use]
    pub fn weather(&self) -> WeatherAudio {
        self.weather
    }

    fn rooms(&self) -> Rooms<'_> {
        self.rooms.as_deref().map_or(Rooms::NONE, |rooms| Rooms { rooms, origin: self.rooms_origin })
    }
}

/// Whether Mobile-Low's room reverb crossfades on two reverbs, as every other tier's does, or glides one to the
/// next room's settings (M6 U5): its measure-first row's switch, two while two reverbs cost under 2% of real
/// time at its settings.
const MOBILE_LOW_REVERBS: u8 = 2;

/// The reverbs `tier`'s room reverb plays on (M6 U5, spec §5.15): two crossfade on a change of room, one glides.
#[must_use]
pub fn reverb_slots(tier: TierId) -> u8 {
    match tier {
        TierId::MobileLow => MOBILE_LOW_REVERBS,
        TierId::DesktopHigh | TierId::DesktopLow | TierId::MobileHigh => 2,
    }
}

/// The voices `tier` mixes and keeps (M6 U3, spec §5.15): past them, what ranks lowest waits virtual or ends.
#[must_use]
pub fn voice_caps(tier: TierId) -> VoiceCaps {
    let (real, virtual_voices) = match tier {
        TierId::DesktopHigh => (64, 256),
        TierId::DesktopLow => (48, 256),
        TierId::MobileHigh => (40, 192),
        TierId::MobileLow => (24, 128),
    };
    VoiceCaps { real, virtual_voices }
}

/// The output profile a device of `form` plays through (M6 U10, m6-plan §3's "Loudness"): `Home` at a desktop,
/// whatever it's plugged into, and `Portable` on a phone or a tablet, its speaker or earbuds. Nothing reads the
/// OS's route yet, so a phone casting to a television plays `Portable` too: U15 reads the route, and a phone on
/// one that isn't its own speaker or headphones then plays `Home`.
#[must_use]
pub const fn output_profile(form: FormFactor) -> OutputProfile {
    match form {
        FormFactor::Desktop => OutputProfile::Home,
        FormFactor::Mobile => OutputProfile::Portable,
    }
}

/// `--cue`'s one cue, and when it's due.
struct Repeating {
    cue: AssetId,
    repeat: Option<f32>,
    /// Seconds until the next play; none once a cue that doesn't repeat has played.
    next_play: Option<f32>,
}

impl Repeating {
    fn new(option: &CueOption) -> Self {
        Self { cue: option.id, repeat: option.repeat, next_play: Some(0.0) }
    }

    /// The cue, if it's due `dt` seconds after the last frame.
    fn due(&mut self, dt: f32) -> Option<AssetId> {
        let is_due = self.next_play.as_mut().is_some_and(|left| {
            *left -= dt;
            *left <= 0.0
        });
        is_due.then(|| {
            self.next_play = self.repeat;
            self.cue
        })
    }
}

/// What the live link's audio report and a pushed pack's reload need beside the mixer (M6 U12b): the mix's bus
/// names, the pause asked last, and the cooked hashes noted before a push.
#[derive(Default)]
struct Desk {
    /// The mix's buses' names, in its order.
    #[cfg_attr(not(feature = "dev"), expect(dead_code, reason = "only live link's audio report reads them"))]
    buses: Vec<String>,
    /// The last update asked for the pause snapshot.
    paused: bool,
    /// Each held cue's, sound's and the score's cooked hash, as the mounted packs had them when last noted, beside
    /// what it was of.
    #[cfg(feature = "dev")]
    noted: HashMap<AssetId, (live::Noted, [u8; 32])>,
    /// The mixer's held generation when they were noted: none before the first.
    #[cfg(feature = "dev")]
    noted_generation: Option<u64>,
}

impl Desk {
    fn of(mix: Option<&Mix>) -> Self {
        let buses = match mix {
            Some(mix) => mix.buses.iter().map(|bus| bus.name.clone()).collect(),
            None => Mix::plain().buses.into_iter().map(|bus| bus.name).collect(),
        };
        Self { buses, ..Self::default() }
    }
}

/// The audio system on the real device, playing `--cue`'s one cue or a fight's: what a window hears.
pub struct DeviceAudio {
    system: AudioSystem<KiraBackend<CpalOutput>>,
    random: CueRng,
    /// The zone's ambience's picks (M6 U7), apart from the fight's.
    ambience_random: CueRng,
    /// The score a fight's phase plays.
    score: Option<AssetId>,
    /// `--cue`'s.
    repeating: Option<Repeating>,
    /// This frame's, the character's, a fight's and the zone's ambience's.
    emitters: Vec<Emitter>,
    /// This frame's starts, the fight's and the zone's ambience's.
    requests: Vec<CueRequest>,
    occlusion: Occlusion,
    ambience: Ambience,
    /// The ambience's cues whose sounds stream (M6 U7), sorted.
    ambience_streams: Vec<AssetId>,
    /// The zone on stage's cues on their way, when it brought some the mixer hadn't.
    zone_cues: ZoneCues,
    /// The weather's thunders asked of the mixer (M6 W8b), in all: [`Self::thunders_asked`].
    thunders: u64,
    /// Seconds until the next stats line.
    report_in: f32,
    desk: Desk,
}

/// The audio-IO worker's start (M6 J3): the class the platform gives a stream worker (`WorkerKind::Stream`, the
/// default class: at utility a loaded machine starved the job system's IO workers, and a stream's ring is 171 ms
/// deep), counted apart from the job system's pools.
fn start_stream_worker() {
    sapphire_platform::start_worker(sapphire_platform::WorkerKind::Stream);
}

impl DeviceAudio {
    /// `--cue`'s cue on the device. `None`, logged, if the OS won't set up audio.
    pub fn new(
        option: &CueOption,
        platform: &mut Platform,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<Option<Self>, AppInitError> {
        let sounds = ShowSounds { cues: vec![option.id], mix: Some(SHIPPED_MIX), ..ShowSounds::default() };
        let audio = Self::for_show(&sounds, platform, content, renderer, gpu)?;
        Ok(audio.map(|audio| Self { repeating: Some(Repeating::new(option)), ..audio }))
    }

    /// Loads `sounds` and opens the device, with nothing due to play. `None`, logged, if the OS won't
    /// set up audio. A window's game loads them off the frame instead ([`SoundsLoad`]).
    pub fn for_show(
        sounds: &ShowSounds,
        platform: &mut Platform,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<Option<Self>, AppInitError> {
        let loaded = load(sounds, content, renderer, gpu)?;
        Self::open(ReadySounds { loaded, score: sounds.score }, platform)
    }

    /// Opens the device for sounds a [`SoundsLoad`] has made ready, with nothing due to play. `None`, logged,
    /// if the OS won't set up audio.
    pub fn open(ready: ReadySounds, platform: &mut Platform) -> Result<Option<Self>, AppInitError> {
        Self::prepare(platform).map(|prepared| Self::open_prepared(ready, prepared)).transpose()
    }

    /// Tells the OS the app plays sound ([`Platform::prepare_audio`]), on the platform's thread, the one it may
    /// be told on: what opening a device needs first, anywhere ([`Self::open_prepared`]). `None`, logged, if the
    /// OS won't set up audio.
    pub fn prepare(platform: &mut Platform) -> Option<AudioPrepared> {
        match platform.prepare_audio() {
            Ok(()) => Some(AudioPrepared(())),
            Err(error) => {
                tracing::warn!(target: LOG_TARGET, %error, "no audio this run");
                None
            }
        }
    }

    /// Opens the device for `ready`, on any thread, once [`Self::prepare`] has: the default output found, the
    /// mixer made and the sounds handed to it, which a [`DeviceOpening`] does on the warm-up pool.
    pub fn open_prepared(ready: ReadySounds, _: AudioPrepared) -> Result<Self, AppInitError> {
        let ReadySounds { loaded, score } = ready;
        let zone_cues = ZoneCues::holding(loaded.ambience.clone());
        let Ok(mut backend) = KiraBackend::<CpalOutput>::new(());
        backend.set_stream_start(start_stream_worker);
        let mut system = AudioSystem::new(backend);
        system.set_output_profile(output_profile(FormFactor::CURRENT));
        system.set_dynamic_range(DynamicRange::default());
        let desk = Desk::of(loaded.mix.as_ref());
        add_loaded(&mut system, loaded)?;
        let ambience_streams = streaming_ambience(&system, &zone_cues.held, &[]);
        Ok(Self {
            system,
            random: CueRng::new(CUE_SEED),
            ambience_random: CueRng::new(AMBIENCE_SEED),
            score,
            repeating: None,
            emitters: Vec::with_capacity(occlusion::MAX_MEASURED),
            requests: Vec::with_capacity(REQUESTS),
            occlusion: Occlusion::new(),
            ambience: Ambience::new(),
            ambience_streams,
            zone_cues,
            thunders: 0,
            report_in: REPORT_EVERY,
            desk,
        })
    }

    /// What the conversation's line says as of the last [`Self::update`] (M5 C6): its sound's mouth curve at
    /// its voice's playhead, until the voice ends or is cut. Allocates nothing.
    #[must_use]
    pub fn said(&self) -> Option<Said> {
        said(&self.system)
    }

    /// Follows the zone on stage (M6 U7, after its review): on the frame a zone arrives (a reload, or the first after
    /// the device opened) or a zone coming is read (a trip's, M6 line 51: `Scene::coming_sounds`) whose ambience
    /// names cues the mixer hasn't, reads them and starts their decode on the warm-up pool; on the frame that takes
    /// them, adds them. Until then those cues play nothing and take no place, so a trip's zone plays its ambience
    /// from its arrival. A cue that doesn't read or decode is logged, the rest play, and it's asked for again after a
    /// wait. A zone's cues stay loaded while it's on stage or coming, and the thunder while the weather may strike;
    /// once neither the zone on stage nor any coming names one, it leaves the mixer as soon as no voice plays it (line
    /// 51), so a neighbour prefetched and not gone to, or a storm left, keeps nothing, and a bed fading out fades to
    /// its end. Call once a frame, before [`Self::update`]: a frame with nothing new allocates nothing and waits for
    /// nothing, the frame a leaving cue's last voice ends included ([`AudioSystem::remove_cue`]).
    pub fn follow_zone(
        &mut self,
        scene: &Scene,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<(), AppInitError> {
        let sounds = scene.sound().ambience;
        follow_zone(
            &mut self.system,
            &mut self.ambience_streams,
            &mut self.zone_cues,
            sounds.as_ref(),
            scene.coming_sounds(),
            scene.may_thunder(),
            |missing| begin_zone_cues(&missing, content, renderer, gpu),
        )
    }

    /// What the last [`Self::update`] heard (M6 U14): [`Self::said`], and the lines it started. Allocates nothing.
    #[must_use]
    pub fn heard(&self) -> Heard<'_> {
        Heard { said: said(&self.system), lines: self.system.heard_lines() }
    }

    /// One frame, `dt` real seconds after the last: plays `--cue`'s cue when it's due and what a fight
    /// asks, and follows the OS's interruptions and the scene.
    pub fn update(&mut self, dt: f32, platform: &Platform, scene: SceneSound, fight: CueSounds<'_>) {
        let (interrupted, reactivated) = platform.poll_audio_session();
        self.system.set_audio_session(interrupted, reactivated);
        if fight.started_over {
            self.system.stop_voices();
        }
        let due = self.repeating.as_mut().and_then(|repeating| repeating.due(dt));
        let requests = due.map(|cue| [CueRequest::new(cue, CueTarget::On(CHARACTER))]);
        let cues = requests.as_ref().map_or(fight.requests, |requests| requests.as_slice());
        self.desk.paused = fight.paused;
        let mut heard = Gathered {
            emitters: &mut self.emitters,
            requests: &mut self.requests,
            occlusion: &mut self.occlusion,
            ambience: &mut self.ambience,
            ambience_streams: &self.ambience_streams,
            thunders: &mut self.thunders,
        };
        let (parameters, starts) = heard.gather(&self.system, dt, &scene, &fight, cues);
        let frame = AudioFrame {
            world_time_scale: scene.world_time_scale.min(fight.world_time_scale),
            snapshots: fight.snapshots(),
            emitters: &self.emitters,
            cues: &self.requests[..starts],
            ambience: &self.requests[starts..],
            lines: fight.lines,
            speech: fight.speech,
            music: music(self.score, &fight),
            rooms: scene.rooms(),
            parameters,
            ..AudioFrame::new(dt, scene.listener)
        };
        self.system.set_voice_caps(voice_caps(scene.tier));
        self.system.set_reverb_slots(reverb_slots(scene.tier));
        self.system.update_apart(&frame, &mut self.random, &mut self.ambience_random);
        self.report_in -= dt;
        if self.report_in <= 0.0 {
            self.report_in = REPORT_EVERY;
            self.report();
        }
    }

    /// The player's volume, a share of full.
    pub fn set_volume(&mut self, volume: f32) {
        self.system.set_volume(volume);
    }

    /// The player's volumes (M4 A2): every sound's, and each kind's under it.
    pub fn set_volumes(&mut self, volumes: Volumes) {
        self.system.set_volumes(volumes);
    }

    /// Whether every sound plays in one channel (M4 A2).
    pub fn set_mono(&mut self, mono: bool) {
        self.system.set_mono(mono);
    }

    /// How much of the mix's loudness range the player hears (M6 U10): [`DynamicRange::default`] until they choose.
    pub fn set_dynamic_range(&mut self, range: DynamicRange) {
        self.system.set_dynamic_range(range);
    }

    /// How late the mix reaches the device past when it was asked (M6 U10): the master limiter's look-ahead, which
    /// the device's own latency adds to.
    #[must_use]
    pub fn mix_latency(&self) -> Duration {
        self.system.mix_latency()
    }

    /// The player's audio delay (M6 U15): what the device's own latency leaves out, as a Bluetooth output's often
    /// is, up to [`MAX_OUTPUT_DELAY`]. Zero is the device's word alone.
    pub fn set_output_delay(&mut self, delay: Duration) {
        self.system.set_output_delay(delay);
    }

    /// Chooses the language voice lines are spoken in, a BCP 47 tag, apart from the text's: whether the
    /// fight's lines are in it. The next line is routed by it; one playing plays on in its own.
    pub fn set_voice_language(&mut self, locale: &str) -> bool {
        self.system.set_voice_language(locale)
    }

    /// The language that speaks a line the chosen one lacks (M6 U13a), if the fight has lines in it.
    #[must_use]
    pub fn voice_base_language(&self) -> Option<&str> {
        self.system.voice_route().base_language()
    }

    /// Starts adding `locale`'s voice lines of `sounds`, the show's, once the install holds its pack (M6 U13b:
    /// downloaded while the game ran), reading nothing on the frame: its pack mounts and its lines load through
    /// the asset server's asynchronous path, then decode on the warm-up pool ([`Self::finish_voice_language`]
    /// moves them on and hands them over). None if the mixer has them already.
    pub fn begin_voice_language(
        &self,
        locale: &str,
        sounds: &ShowSounds,
        content: &mut Content,
    ) -> Option<VoiceLoad> {
        begin_voice_language(&self.system, locale, sounds, content)
    }

    /// Moves `load` on, without waiting, after the frame's [`Content::update`]: `None` while its loads are in
    /// flight or its decode runs, then once whether its lines joined the mixer.
    pub fn finish_voice_language(
        &mut self,
        load: &mut VoiceLoad,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Option<Result<bool, AppInitError>> {
        finish_voice_language(&mut self.system, load, content, renderer, gpu)
    }

    /// Takes `locale`'s voice lines out, their voices stopped, and unmounts its pack, before the install deletes it
    /// (M6 U13b): whether it had lines. The next line asked for in it is the base's.
    pub fn remove_voice_language(
        &mut self,
        locale: &str,
        content: &mut Content,
    ) -> Result<bool, AppInitError> {
        remove_voice_language(&mut self.system, locale, content)
    }

    /// The voice lines routed, and which fell back (M6 U13a).
    #[must_use]
    pub fn voice_route(&self) -> &sapphire_audio::VoiceRoute {
        self.system.voice_route()
    }

    /// The app went to the background, or came back, where it asks the OS for audio again first.
    pub fn set_background(&mut self, background: bool, platform: &mut Platform) {
        if !background {
            platform.activate_audio();
            let (interrupted, reactivated) = platform.poll_audio_session();
            self.system.set_audio_session(interrupted, reactivated);
        }
        self.system.set_background(background);
    }

    /// The weather's thunders asked of the mixer since it opened (M6 W8b, rule R9): a thunder due while the mixer
    /// hasn't the thunder's cue isn't asked, and isn't counted.
    #[must_use]
    pub fn thunders_asked(&self) -> u64 {
        self.thunders
    }

    /// The counters, for the overlay: the mixer's, what measuring occlusion did (M6 U6) and what the zone's ambience
    /// asked for (M6 U7).
    #[cfg(feature = "dev")]
    pub fn stats(&self) -> AudioStats {
        AudioStats {
            occlusion: self.occlusion.stats(),
            ambience: self.ambience.stats(),
            ..self.system.stats()
        }
    }

    /// The stats line, which is all a phone with no one listening can say about its sound: with the output's latency
    /// by its parts (M6 U15).
    fn report(&mut self) {
        let stats = self.system.stats();
        let latency = self.system.output_latency();
        let occlusion = self.occlusion.stats();
        let ambience = self.ambience.stats();
        let peak = self.system.take_peak();
        let device = stats.device;
        tracing::info!(
            target: LOG_TARGET,
            state = %device.state,
            sample_rate = device.sample_rate,
            channels = device.channels,
            callbacks = device.callbacks,
            frames = device.frames,
            xruns = device.xruns,
            streams = device.streams_opened,
            low_latency_refused = device.low_latency_refused,
            voices = stats.voices,
            virtual_voices = stats.virtual_voices,
            played = stats.cues_played,
            stolen = stats.voices_stolen,
            virtualized = stats.voices_virtualized,
            revived = stats.voices_revived,
            dropped_no_output = stats.dropped_no_output,
            dropped_voice_limit = stats.dropped_voice_limit,
            dropped_unknown = stats.dropped_unknown,
            groups_unknown = stats.groups_unknown,
            following = stats.voices_following,
            lines = stats.lines_asked,
            lines_in_base = stats.lines_in_base,
            lines_missing = stats.lines_missing,
            lines_unloaded = stats.lines_unloaded,
            phase_changes = stats.music_phase_changes,
            transitions = stats.music_transitions,
            stingers = stats.music_stingers,
            stingers_refused = stats.music_stingers_refused,
            decoded_bytes = stats.decoded_bytes,
            sound_streams = stats.streams.open,
            stream_underruns = stats.streams.underruns,
            stream_skipped = stats.streams.skipped,
            occlusion_rays = occlusion.rays,
            occlusion_skipped = occlusion.rays_skipped,
            occlusion_by_room = occlusion.closed_by_room,
            occlusion_tests = occlusion.narrow_tests,
            ambience_beds = ambience.beds,
            ambience_emitters = ambience.emitters,
            ambience_streamed = ambience.streamed,
            ambience_left_out = ambience.left_out,
            scattered = ambience.scattered,
            scatter_skipped = ambience.scatter_skipped,
            update_us = stats.update.as_micros() as u64,
            update_peak_us = peak.as_micros() as u64,
            mix_load = format_args!("{:.4}", device.mix_load()),
            mix_max_us = device.mix_nanos_max / 1_000,
            mix_latency_us = latency.mix.as_micros() as u64,
            device_latency_us = latency.device.as_micros() as u64,
            device_latency_raw_us = device.latency.as_micros() as u64,
            device_latency_reported = device.latency_reported,
            audio_delay_ms = latency.delay.as_millis() as u64,
            output_latency_us = latency.total().as_micros() as u64,
            profile = ?self.system.output_profile(),
            "audio stats"
        );
    }
}

/// The most sounds a fight's dispatcher hands over a frame: `sapphire_cues::MAX_FRAME_SOUNDS`, every live voice the
/// mixer keeps, real and virtual, which the stage names from the mixer's side.
const FIGHT_SOUNDS: usize = sapphire_audio::MAX_VOICES + sapphire_audio::MAX_VIRTUAL_VOICES;

/// Room for a frame's starts without growing: the most a fight hands over, the ambience's most and every thunder due
/// (fixed after M6 Z3's audio review: 214, room for 64 of the fight's, where the fight may hand over 320).
const REQUESTS: usize = FIGHT_SOUNDS + ambience::MOST_REQUESTS + MAX_THUNDERS;

/// What a frame hands the mixer besides the fight's own: the emitters and starts it gathers into, the occlusion
/// it measures and the zone's ambience it chooses (M6 U7), one path for the device and an offline mix.
struct Gathered<'a> {
    emitters: &'a mut Vec<Emitter>,
    requests: &'a mut Vec<CueRequest>,
    occlusion: &'a mut Occlusion,
    ambience: &'a mut Ambience,
    ambience_streams: &'a [AssetId],
    /// The weather's thunders asked for, in all (M6 W8b).
    thunders: &'a mut u64,
}

impl Gathered<'_> {
    /// Gathers the frame's emitters (the character's, the fight's, the ambience's points, then its beds) and starts
    /// (`cues`, then the ambience's), measures the emitters' occlusion, beds left out, and gives the frame's
    /// parameters, the fight's with the ambience's over them, and how many of the starts are `cues`, the rest being
    /// the ambience's. Allocates nothing: the fight's, the ambience's and the thunders' most fit `REQUESTS`.
    fn gather<B: AudioBackend>(
        &mut self,
        system: &AudioSystem<B>,
        dt: f32,
        scene: &SceneSound,
        fight: &CueSounds<'_>,
        cues: &[CueRequest],
    ) -> (FrameParameters, usize) {
        self.emitters.clear();
        self.emitters.push(Emitter::new(CHARACTER, scene.character, scene.hitstop));
        self.emitters.extend_from_slice(fight.emitters);
        self.requests.clear();
        self.requests.extend_from_slice(cues);
        let starts = self.requests.len();
        // Every voice stopped: the ambience hands its sounds over again.
        if fight.started_over {
            self.ambience.forget_heard();
        }
        let hearing = Hearing {
            sounds: scene.ambience.as_ref(),
            origin: scene.rooms_origin,
            listener: scene.listener.position,
            hour: scene.hour,
            wetness: scene.wetness,
            weather: scene.weather,
            rooms: scene.rooms(),
            seconds: scene.seconds,
            dt,
        };
        let knows = Knows { system, streams: self.ambience_streams };
        let asked = self.ambience.frame(&hearing, fight.parameters, &knows);
        self.emitters.extend_from_slice(asked.points);
        self.requests.extend_from_slice(asked.requests);
        // The weather's thunders due (M6 W8b), each where its strike fell, if the mixer has the cue (`follow_zone`
        // loads it while the weather may strike).
        if system.cue_reach(THUNDER_CUE).is_some() {
            let thunders = scene.thunders.iter().flatten();
            let asked = self.requests.len();
            self.requests
                .extend(thunders.map(|thunder| CueRequest::new(THUNDER_CUE, CueTarget::At(thunder.place))));
            *self.thunders += (self.requests.len() - asked) as u64;
        }
        occlude(self.occlusion, system, scene, fight, self.requests, self.emitters);
        // A bed is heard all round the listener: nothing stands between.
        self.emitters.extend_from_slice(asked.beds);
        (asked.parameters, starts)
    }
}

/// What the ambience asks of the mixer, answered by `system` and the ambience's streamed cues.
struct Knows<'a, B: AudioBackend> {
    system: &'a AudioSystem<B>,
    streams: &'a [AssetId],
}

impl<B: AudioBackend> MixerKnows for Knows<'_, B> {
    fn reach(&self, cue: AssetId) -> Option<f32> {
        self.system.cue_reach(cue)
    }

    fn streams(&self, cue: AssetId) -> bool {
        self.streams.binary_search(&cue).is_ok()
    }

    fn voiced(&self, emitter: EmitterId) -> bool {
        self.system.has_voice(emitter)
    }
}

/// Measures the frame's `emitters`' occlusion for `system` (M6 U6), if its mix occludes anything: by the scene's
/// rooms and listener, within its tier's rays, through the fight's scenery, for those heard or asked for by
/// `cues` and the fight's lines and speech. After the frame's fixed steps, before the mixer's update.
fn occlude<B: AudioBackend>(
    occlusion: &mut Occlusion,
    system: &AudioSystem<B>,
    scene: &SceneSound,
    fight: &CueSounds<'_>,
    cues: &[CueRequest],
    emitters: &mut [Emitter],
) {
    if !system.occludes() {
        return;
    }
    let at = Measure {
        world: fight.scenery,
        listener: scene.listener.position,
        rooms: scene.rooms(),
        budget: occlusion_rays(scene.tier),
        own: fight.controlled,
    };
    occlusion.measure(&at, emitters, |id| heard_or_asked(system, id, cues, fight.lines, fight.speech));
}

/// The music `score` plays for `fight`, if there's both a score and a phase: a boss's named phase in place of
/// [`RUNNING`] only.
fn music<'a>(score: Option<AssetId>, fight: &CueSounds<'a>) -> Option<MusicRequest<'a>> {
    let phase = fight.music_phase?;
    let instead = fight.boss_phase.filter(|_| phase == RUNNING);
    Some(MusicRequest { score: score?, phase, instead })
}

/// A show's sounds on their way to a [`DeviceAudio`] (M4 H4): read out of their pack on the frame that asks,
/// a few milliseconds, and decoded on the warm-up pool, the 50 ms that was once the window's first title frame.
pub struct SoundsLoad {
    score: Option<AssetId>,
    decoding: Option<mpsc::Receiver<Result<Loaded, String>>>,
}

impl SoundsLoad {
    /// Reads `sounds`, the voice lines' cues with the table's, and starts decoding them off the frame.
    pub fn begin(
        sounds: &ShowSounds,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<Self, AppInitError> {
        let read = read(sounds, content, None, None, renderer, gpu)?;
        let (sender, decoding) = mpsc::channel();
        sapphire_jobs::spawn_warm_up(move || {
            let _ = sender.send(read.decode());
        });
        Ok(Self { score: sounds.score, decoding: Some(decoding) })
    }

    /// The sounds once they're decoded, without waiting: `None` while they aren't, and then once.
    pub fn take(&mut self) -> Option<Result<ReadySounds, AppInitError>> {
        let loaded = take_worker(&mut self.decoding, "decoding the sounds panicked")?;
        Some(loaded.map(|loaded| ReadySounds { loaded, score: self.score }))
    }
}

/// That the OS has been told the app plays sound ([`DeviceAudio::prepare`]), which a device opened anywhere needs.
#[derive(Clone, Copy, Debug)]
pub struct AudioPrepared(());

/// A show's sounds on their way to the device (M4 H8): read on the frame that asks, as a [`SoundsLoad`] reads
/// them, then decoded and the device opened for them on the warm-up pool. Finding the default output and making
/// the mixer take tens of milliseconds on some OSes, which were a title frame's.
pub struct DeviceOpening {
    opening: Option<mpsc::Receiver<Result<DeviceAudio, String>>>,
}

impl DeviceOpening {
    /// Reads `sounds`, and starts decoding them and opening the device for them off the frame.
    pub fn begin(
        sounds: &ShowSounds,
        prepared: AudioPrepared,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<Self, AppInitError> {
        let read = read(sounds, content, None, None, renderer, gpu)?;
        let score = sounds.score;
        let (sender, opening) = mpsc::channel();
        sapphire_jobs::spawn_warm_up(move || {
            let opened = read.decode().and_then(|loaded| {
                let stopwatch = Stopwatch::start();
                let audio = DeviceAudio::open_prepared(ReadySounds { loaded, score }, prepared);
                let audio = audio.map_err(|error| error.to_string())?;
                let open = stopwatch.elapsed();
                tracing::info!(target: LOG_TARGET, ?open, "audio set up off the frame: its device asked for and its mixer made");
                Ok(audio)
            });
            let _ = sender.send(opened);
        });
        Ok(Self { opening: Some(opening) })
    }

    /// The device once it's open, without waiting: `None` while it isn't, and then once.
    pub fn take(&mut self) -> Option<Result<DeviceAudio, AppInitError>> {
        take_worker(&mut self.opening, "opening the audio device panicked")
    }
}

/// A worker sends at most one result. Once taken even a disconnected channel is finished.
fn take_worker<T>(
    worker: &mut Option<mpsc::Receiver<Result<T, String>>>,
    disconnected: &'static str,
) -> Option<Result<T, AppInitError>> {
    let result = match worker.as_ref()?.try_recv() {
        Ok(result) => result.map_err(AppInitError::msg),
        Err(mpsc::TryRecvError::Empty) => return None,
        Err(mpsc::TryRecvError::Disconnected) => Err(AppInitError::msg(disconnected)),
    };
    *worker = None;
    Some(result)
}

/// A show's sounds, decoded or to stream, for [`DeviceAudio::open`].
pub struct ReadySounds {
    loaded: Loaded,
    score: Option<AssetId>,
}

impl ReadySounds {
    /// How many sounds there are, decoded or to stream.
    #[must_use]
    pub fn sounds(&self) -> usize {
        self.loaded.sounds().count()
    }

    /// How many of them stream (M6 U8b), never decoded.
    #[must_use]
    pub fn streamed(&self) -> usize {
        self.loaded.sounds().filter(|held| matches!(held, Held::Streamed(_))).count()
    }

    /// How many streamed sounds' cooked copies the asset server still holds after the read (M6 U8b): 0, as the
    /// mixer's copy is the one resident, unless something else uses one.
    #[must_use]
    pub fn kept_in_server(&self) -> usize {
        self.loaded.kept
    }
}

/// Loads `sounds` and decodes those held whole, the voice lines' cues with the table's: what a mixer holds from
/// then on.
fn load(
    sounds: &ShowSounds,
    content: &mut Content,
    renderer: &mut Renderer,
    gpu: &GpuContext,
) -> Result<Loaded, AppInitError> {
    read(sounds, content, None, None, renderer, gpu)?.decode().map_err(AppInitError::msg)
}

/// [`load`]'s first half: `sounds` read, and a copy of each of theirs to decode or stream. With `only`, the voice
/// lines of that language alone (M6 U13b: one added once its pack is downloaded). A language whose pack isn't
/// mounted has no lines (M6 U13b): the install doesn't hold it, and the base's speak for it. `held`, a residency
/// that made them resident, keeps them so until they're copied out, and goes before the asset server lets go of
/// its copies.
fn read(
    sounds: &ShowSounds,
    content: &mut Content,
    only: Option<&str>,
    held: Option<VoiceResidency>,
    renderer: &mut Renderer,
    gpu: &GpuContext,
) -> Result<Read, AppInitError> {
    let stopwatch = Stopwatch::start();
    let mut read = HashSet::new();
    let mut voices = Vec::new();
    let mut voice_ids = Vec::new();
    for &id in &sounds.voices {
        if let Some(lines) = content.load_voice_lines(id, renderer, gpu)? {
            voice_ids.push(id);
            if only.is_none_or(|locale| lines.locale == locale) {
                voices.push(lines);
            }
        }
    }
    let lines: HashSet<AssetId> =
        voices.iter().flat_map(|lines| lines.lines.iter().map(|line| line.cue)).collect();
    // A line's cue alone, which no effect or zone shares: one that won't load leaves its lines out (M6 Z3), and
    // they fall back as lines their language lacks do (plan §3, "Voice languages": per line). Any other is fatal.
    // The score's stingers aren't known yet: one that's a line's cue too is loaded again with them, fatally.
    let mut line_cues = lines_alone(sounds, &[], lines.iter().copied());
    let mut cues = sounds.cues.clone();
    cues.extend(lines.iter().copied());
    cues.extend(sounds.ambience.iter().copied());
    cues.sort_unstable();
    cues.dedup();
    // A line's cue a residency settled without making ready (M6 Z3: it failed, or no mounted pack has it) is left
    // out as it is. Loading it again would retry it, and wait on the frame for it to fail again, where a residency's
    // read waits on nothing. The boot's read, which waits on everything, loads each again.
    let unready: Vec<(AssetId, String)> = match &held {
        Some(held) => {
            (line_cues.iter()).filter_map(|&id| content.unready_cue(held, id).map(|why| (id, why))).collect()
        }
        None => Vec::new(),
    };
    let mut load = |id: AssetId| match unready.iter().find(|(unready, _)| *unready == id) {
        Some((_, why)) => Err(AppInitError::msg(format!("the cue {id}: {why}"))),
        None => content.load_cue(id, &mut read, renderer, gpu),
    };
    let mut unloaded = Vec::new();
    let mut cues = (cues.iter())
        .filter_map(|&id| match load(id) {
            Ok((cue, sounds)) => Some(Ok((id, cue, sounds))),
            Err(error) if line_cues.binary_search(&id).is_ok() => {
                tracing::warn!(
                    target: LOG_TARGET,
                    cue = %id,
                    %error,
                    "a voice line's cue didn't load: its lines fall back to the base language or their captions"
                );
                unloaded.push(id);
                None
            }
            Err(error) => Some(Err(error)),
        })
        .collect::<Result<Vec<_>, AppInitError>>()?;
    let lines_unloaded = leave_out_lines(&mut voices, &unloaded);
    line_cues.retain(|id| !unloaded.contains(id));
    let score = match sounds.score {
        Some(id) => {
            Some(content.load_score(id, &mut read, renderer, gpu).map(|(score, stems)| (id, score, stems))?)
        }
        None => None,
    };
    // A score's stingers (M6 U9) are cues it plays as effects, loaded after the rest.
    let mut stingers: Vec<AssetId> = score.iter().flat_map(|(_, score, _)| score.stingers()).collect();
    stingers.sort_unstable();
    stingers.dedup();
    for &id in &stingers {
        if !cues.iter().any(|(loaded, _, _)| *loaded == id) {
            let (cue, sounds) = content.load_cue(id, &mut read, renderer, gpu)?;
            cues.push((id, cue, sounds));
        }
    }
    // A stinger is an effect, whose sound that won't decode is fatal, even where a line speaks by it too.
    let line_cues = lines_alone(sounds, &stingers, line_cues.into_iter());
    let uses = sound_uses(
        sounds,
        &stingers,
        cues.iter().map(|(id, cue, _)| (*id, cue)),
        score.as_ref().map(|(_, score, _)| score),
    );
    let mut streamed = Vec::new();
    let mut tag = |sounds: Vec<(AssetId, Sound)>| -> Vec<(AssetId, Sound, SoundUse)> {
        sounds
            .into_iter()
            .map(|(id, sound)| {
                let used = uses.of_sound(id);
                if uses.shared(id) {
                    tracing::info!(
                        target: LOG_TARGET,
                        sound = %id,
                        "a sound's holding: an effect's, which a line or a score uses too, held whole"
                    );
                }
                if Holding::of(&sound, used).streams() {
                    streamed.push(id);
                }
                (id, sound, used)
            })
            .collect()
    };
    let cues: Vec<ReadCue> = cues.into_iter().map(|(id, cue, sounds)| (id, cue, tag(sounds))).collect();
    let score = score.map(|(id, score, stems)| (id, score, tag(stems)));
    // The ambience's cues a sound of which streams, each a ring while it's real: the ambience hands over few. A cue
    // counts when any of its sounds streams, even one another cue of the read brought, as a reload counts them. The
    // ambience's cues are those the load took for a zone's (`cue_role`): one the show's table or a score names too is
    // an effect's here, so a reload, which holds the seeded cues as a zone's, takes it for an effect's as well.
    let mut ambience: Vec<AssetId> = (cues.iter())
        .map(|(id, _, _)| *id)
        .filter(|id| cue_role(sounds, &stingers, id) == CueRole::Ambience)
        .collect();
    ambience.sort_unstable();
    // The mixer streams from its own copies: the asset server lets its go, and first the voice lines, the line cues
    // and the score that hold them as dependencies, all copied out by now (a later read loads them again).
    let parents = voice_ids
        .into_iter()
        .chain(cues.iter().map(|(id, _, _)| *id).filter(|id| !sounds.cues.contains(id)))
        .chain(sounds.score);
    // Copied out: what held them may go, so the server lets go of the streamed sounds' copies.
    drop(held);
    let kept = streamed.len() - content.let_go_audio(parents, &streamed);
    if kept > 0 {
        tracing::warn!(
            target: LOG_TARGET,
            kept,
            "streamed sounds' cooked copies stay in the asset server: something else uses them"
        );
    }
    let mix = sounds.mix.map(|id| content.load_mix(id, renderer, gpu)).transpose()?;
    Ok(Read {
        cues,
        score,
        voices,
        line_cues,
        lines_unloaded,
        mix,
        kept,
        ambience,
        took: stopwatch.elapsed(),
    })
}

/// Takes the lines whose cue is one of `cues` out of `voices`' tables (M6 Z3): cues that didn't load or decode, each
/// logged where it failed. How many lines went. A table left with none stays, so its language is still known to the
/// mixer and isn't read again; each of its lines falls back.
fn leave_out_lines(voices: &mut [VoiceLines], cues: &[AssetId]) -> u64 {
    if cues.is_empty() {
        return 0;
    }
    let mut left_out = 0;
    for table in voices {
        let before = table.lines.len();
        table.lines.retain(|line| !cues.contains(&line.cue));
        left_out += (before - table.lines.len()) as u64;
    }
    left_out
}

/// How each sound of `cues` and `score` is used, over all of them together, `sounds` and `stingers` saying what
/// each cue is ([`sound_uses_of`]'s rule): a cue the show's table names, or a stinger, an effect's; a zone's ambience
/// cue a zone's; any other a line's. Cues read apart lose this, so a zone's are read together.
fn sound_uses<'a>(
    sounds: &ShowSounds,
    stingers: &[AssetId],
    cues: impl Iterator<Item = (AssetId, &'a Cue)>,
    score: Option<&Score>,
) -> SoundUses {
    sound_uses_of(cues.map(|(id, cue)| (cue_role(sounds, stingers, &id), cue)), score)
}

/// Of `lines`, the voice lines' cues, those the load takes for a line's alone ([`cue_role`]), sorted: those whose
/// lines a cue or sound that won't load leaves out (M6 Z3), where any other cue's is fatal.
fn lines_alone(
    sounds: &ShowSounds,
    stingers: &[AssetId],
    lines: impl Iterator<Item = AssetId>,
) -> Vec<AssetId> {
    let mut alone: Vec<AssetId> =
        lines.filter(|id| cue_role(sounds, stingers, id) == CueRole::Line).collect();
    alone.sort_unstable();
    alone.dedup();
    alone
}

/// What the load takes a cue for, the one rule [`sound_uses`] holds its sounds by and the zone's held cues are seeded
/// by: a cue the show's table names, or a stinger, an effect's, even when a zone's ambience names it too; a zone's
/// ambience cue a zone's; any other a line's.
fn cue_role(sounds: &ShowSounds, stingers: &[AssetId], id: &AssetId) -> CueRole {
    if sounds.cues.contains(id) || stingers.contains(id) {
        CueRole::Effect
    } else if sounds.ambience.contains(id) {
        CueRole::Ambience
    } else {
        CueRole::Line
    }
}

/// What a cue is to the mixer, for how its sounds are held ([`sound_uses_of`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CueRole {
    /// A show's or a fight's effect, a score's stinger (M6 U9), or any cue neither a line nor a zone's.
    Effect,
    /// A voice line's (M5 C6): a cue a voice table speaks by.
    Line,
    /// A zone's ambience (M6 U7): a bed's or an emitter's loop, or a scatterer's one-shot.
    Ambience,
}

/// The one rule for how a sound is held, over every cue and the score together (M6 U8b, U7; one rule since line 29's
/// review of M6 U12b): an effect's sounds are an effect's, a line's a line's, a zone's looped ambience a loop's and
/// its one-shot an effect's, and the score's stems a score's; an effect wins wherever its sound is also a line's, a
/// stem's or a loop's, so it's held whole. The stage's load, a pushed pack's reload (`live`) and the editor's
/// audition all hold by it, so a long bed streams in each.
pub fn sound_uses_of<'a>(
    cues: impl IntoIterator<Item = (CueRole, &'a Cue)>,
    scores: impl IntoIterator<Item = &'a Score>,
) -> SoundUses {
    let used_by = |role: CueRole, cue: &Cue| match role {
        CueRole::Effect => UsedBy::Effect,
        CueRole::Line => UsedBy::Line,
        CueRole::Ambience if cue.looped => UsedBy::Ambience,
        CueRole::Ambience => UsedBy::Effect,
    };
    let users = (cues.into_iter())
        .map(|(role, cue)| (used_by(role, cue), cue.sounds()))
        .chain(scores.into_iter().map(|score| (UsedBy::Score, score.sounds().collect::<Vec<_>>())));
    SoundUses::of(users)
}

/// What [`read`] read: the cues, the score, the voice lines and the mix, each sound still to decode or stream.
struct Read {
    cues: Vec<ReadCue>,
    score: Option<ReadScore>,
    voices: Vec<VoiceLines>,
    /// The cues of `cues` only a voice line uses, sorted: one whose sound won't decode leaves its lines out (M6 Z3).
    line_cues: Vec<AssetId>,
    /// The lines left out of `voices` because their cue didn't load (M6 Z3).
    lines_unloaded: u64,
    mix: Option<Mix>,
    /// The streamed sounds whose cooked copies the asset server still holds after the read (M6 U8b): none, the
    /// mixer's copy being the one resident.
    kept: usize,
    /// The zone ambience's cues among them (M6 U7), sorted.
    ambience: Vec<AssetId>,
    /// How long reading them took.
    took: Duration,
}

impl Read {
    /// Each sound held as [`Holding::of`] says, those held whole decoded: [`load`]'s second half, wherever it runs.
    /// A streamed sound is never decoded; each stem's and line's choice is logged. A line's sound that won't decode
    /// leaves its cue's lines out (M6 Z3); any other sound that won't is an error.
    fn decode(self) -> Result<Loaded, String> {
        let stopwatch = Stopwatch::start();
        let mut mouths = HashMap::new();
        let mut failed = Vec::new();
        let (mut cues, mut score) = {
            let mut hold = |sounds: Vec<(AssetId, Sound, SoundUse)>| -> Vec<(AssetId, Held)> {
                (sounds.into_iter())
                    .filter_map(|(id, mut sound, used)| {
                        // The line's mouth is the mixer's to read, out of the sound either way.
                        if let Some(mouth) = sound.mouth.take() {
                            mouths.insert(id, mouth);
                        }
                        let holding = Holding::of(&sound, used);
                        if used != SoundUse::Effect {
                            let seconds = f64::from(sound.frames) / f64::from(sound.sample_rate.max(1));
                            tracing::info!(
                                target: LOG_TARGET,
                                sound = %id,
                                ?used,
                                seconds = format_args!("{seconds:.2}"),
                                ?holding,
                                "a sound's holding"
                            );
                        }
                        if holding.streams() {
                            return Some((id, Held::Streamed(Arc::new(sound))));
                        }
                        match sound.decode() {
                            Ok(decoded) => Some((id, Held::Whole(decoded))),
                            Err(error) => {
                                failed.push((id, format!("the sound {id}: {error}")));
                                None
                            }
                        }
                    })
                    .collect()
            };
            let cues: Vec<LoadedCue> =
                self.cues.into_iter().map(|(id, cue, sounds)| (id, cue, hold(sounds))).collect();
            // A score's stems loop whole, from their first frame.
            let score = self.score.map(|(id, score, stems)| (id, score, hold(stems)));
            (cues, score)
        };
        let mut voices = self.voices;
        let lines_unloaded = self.lines_unloaded
            + leave_out_undecoded(
                &mut cues,
                score.as_mut(),
                &mut voices,
                &mut mouths,
                &self.line_cues,
                &failed,
            )?;
        let loaded = Loaded {
            cues,
            score,
            voices,
            lines_unloaded,
            mix: self.mix,
            mouths,
            kept: self.kept,
            ambience: self.ambience,
        };
        let (mut decoded, mut frames, mut streamed, mut streamed_frames) = (0, 0, 0, 0);
        for held in loaded.sounds() {
            match held {
                Held::Whole(sound) => (decoded, frames) = (decoded + 1, frames + sound.frames()),
                Held::Streamed(sound) => {
                    (streamed, streamed_frames) = (streamed + 1, streamed_frames + sound.frames as usize);
                }
            }
        }
        let (read, decode) = (self.took, stopwatch.elapsed());
        tracing::info!(
            target: LOG_TARGET,
            cues = loaded.cues.len(),
            score = loaded.score.is_some(),
            languages = loaded.voices.len(),
            sounds = decoded,
            frames,
            streamed,
            streamed_frames,
            ?read,
            ?decode,
            "sounds ready"
        );
        Ok(loaded)
    }
}

/// Takes the cues of `line_cues` that play a sound of `failed` (sounds that didn't decode) out of `cues`, and their
/// lines out of `voices` (M6 Z3): how many lines went. Each sound a cue taken out brought that a cue kept plays goes
/// to that cue, or to the score's stems if it's a stem (read with the cue, which is read first); the rest, and the
/// failed sounds' mouths, go. An error, the sound's, if the score or any other cue plays one: a broken effect or score
/// is a build's fault, and the game stops at its load.
fn leave_out_undecoded(
    cues: &mut Vec<LoadedCue>,
    mut score: Option<&mut LoadedScore>,
    voices: &mut [VoiceLines],
    mouths: &mut HashMap<AssetId, MouthCurve>,
    line_cues: &[AssetId],
    failed: &[(AssetId, String)],
) -> Result<u64, String> {
    if failed.is_empty() {
        return Ok(0);
    }
    let plays_failed = |sounds: &[AssetId]| failed.iter().find(|(id, _)| sounds.contains(id));
    if let Some((_, score, _)) = score.as_deref()
        && let Some((_, error)) = plays_failed(&score.sounds().collect::<Vec<_>>())
    {
        return Err(error.clone());
    }
    let mut left_out = Vec::new();
    for (id, cue, _) in cues.iter() {
        if let Some((_, error)) = plays_failed(&cue.sounds()) {
            if line_cues.binary_search(id).is_err() {
                return Err(error.clone());
            }
            tracing::warn!(
                target: LOG_TARGET,
                cue = %id,
                %error,
                "a voice line's sound didn't decode: its lines fall back to the base language or their captions"
            );
            left_out.push(*id);
        }
    }
    let (gone, mut kept): (Vec<LoadedCue>, Vec<LoadedCue>) =
        std::mem::take(cues).into_iter().partition(|(id, _, _)| left_out.contains(id));
    for (_, _, sounds) in gone {
        for (sound, held) in sounds {
            let stems =
                (score.as_deref_mut()).filter(|(_, score, _)| score.sounds().any(|stem| stem == sound));
            if let Some((_, _, sounds)) = kept.iter_mut().find(|(_, cue, _)| cue.sounds().contains(&sound)) {
                sounds.push((sound, held));
            } else if let Some((_, _, stems)) = stems {
                stems.push((sound, held));
            } else {
                mouths.remove(&sound);
            }
        }
    }
    for (sound, _) in failed {
        mouths.remove(sound);
    }
    *cues = kept;
    Ok(leave_out_lines(voices, &left_out))
}

/// Gives `system` what [`load`] loaded, the mix first.
fn add_loaded<B: AudioBackend>(system: &mut AudioSystem<B>, mut loaded: Loaded) -> Result<(), AppInitError> {
    if let Some(mix) = &loaded.mix {
        system.set_mix(mix).map_err(|error| AppInitError::msg(format!("the mix: {error}")))?;
    }
    let voiced = !loaded.voices.is_empty();
    add_sounds(system, &mut loaded)?;
    // A line the chosen language lacks is the base install's to speak (M6 U13a).
    if !system.set_voice_base_language(BASE_VOICE_LANGUAGE) && voiced {
        tracing::warn!(
            target: LOG_TARGET,
            base = BASE_VOICE_LANGUAGE,
            "no voice lines in the base language: a line the chosen language lacks is its caption alone"
        );
    }
    system.set_voice_language(&LocaleSettings::default().voice);
    Ok(())
}

/// Count the rings the mixer actually needs after combining uses across batches.
fn streaming_ambience<B: AudioBackend>(
    system: &AudioSystem<B>,
    held: &[AssetId],
    leaving: &[AssetId],
) -> Vec<AssetId> {
    let mut streams = Vec::new();
    for (id, cue) in system.held_cues() {
        if (held.binary_search(&id).is_ok() || leaving.contains(&id))
            && cue.sounds().into_iter().any(|sound| system.streams_sound(sound) == Some(true))
        {
            streams.push(id);
        }
    }
    streams.sort_unstable();
    streams
}

/// [`add_loaded`]'s cues, score, voice lines and mouths, without the mix or the languages: what adding one voice
/// language's lines to a mixer adds too (M6 U13b).
fn add_sounds<B: AudioBackend>(system: &mut AudioSystem<B>, loaded: &mut Loaded) -> Result<(), AppInitError> {
    let add = |system: &mut AudioSystem<B>, sounds: Vec<(AssetId, Held)>| {
        for (id, held) in sounds {
            match held {
                Held::Whole(sound) => system.add_sound(id, &sound),
                // For a fixed file, lines and full loops have the same streaming threshold. An effect
                // in either batch requires the whole copy, just as when read together. A pushed change
                // of file or role goes through live::reload instead.
                Held::Streamed(sound) if system.streams_sound(id).is_none() => {
                    system.add_streamed_sound(id, sound)
                }
                Held::Streamed(_) => {}
            }
        }
    };
    for (id, cue, sounds) in std::mem::take(&mut loaded.cues) {
        system.add_cue(id, cue);
        add(system, sounds);
    }
    if let Some((id, score, stems)) = loaded.score.take() {
        add(system, stems);
        system.add_score(id, score);
    }
    for lines in &loaded.voices {
        system.add_voice_lines(lines).map_err(|error| AppInitError::msg(format!("voice lines: {error}")))?;
    }
    system.count_unloaded_lines(std::mem::take(&mut loaded.lines_unloaded));
    for (id, mouth) in std::mem::take(&mut loaded.mouths) {
        system.add_mouth(id, mouth);
    }
    Ok(())
}

/// Reads the voice lines of `locale` for `system` (M6 U13b), once `held` has made them resident and while it keeps
/// them so: its table, its line cues and their sounds copied out as they are, with no update of the asset server and
/// no wait. None if the mixer has them already.
fn read_voice_language<B: AudioBackend>(
    system: &AudioSystem<B>,
    locale: &str,
    sounds: &ShowSounds,
    content: &mut Content,
    held: VoiceResidency,
    renderer: &mut Renderer,
    gpu: &GpuContext,
) -> Result<Option<Read>, AppInitError> {
    if system.voice_route().has(locale) {
        return Ok(None);
    }
    content.set_voice_language(locale);
    let voices = ShowSounds { voices: sounds.voices.clone(), ..ShowSounds::default() };
    read(&voices, content, Some(locale), Some(held), renderer, gpu).map(Some)
}

/// Hands `locale`'s decoded lines to `system`: whether any joined. A language whose lines a load added first, or
/// that has none, adds nothing.
fn join_voice_language<B: AudioBackend>(
    system: &mut AudioSystem<B>,
    locale: &str,
    mut loaded: Loaded,
) -> Result<bool, AppInitError> {
    if loaded.voices.is_empty() || system.voice_route().has(locale) {
        return Ok(false);
    }
    add_sounds(system, &mut loaded)?;
    tracing::info!(target: LOG_TARGET, locale, "a voice language's lines joined the mixer");
    Ok(true)
}

/// Starts `locale`'s lines of `sounds` on their way to `system` (M6 U13b): their pack mounted and their loads asked
/// for at a background priority, nothing read. None if the mixer has them already.
fn begin_voice_language<B: AudioBackend>(
    system: &AudioSystem<B>,
    locale: &str,
    sounds: &ShowSounds,
    content: &mut Content,
) -> Option<VoiceLoad> {
    if system.voice_route().has(locale) {
        return None;
    }
    let residing = Some(content.request_voice_language(locale, &sounds.voices));
    let voices = ShowSounds { voices: sounds.voices.clone(), ..ShowSounds::default() };
    Some(VoiceLoad { locale: locale.to_owned(), voices, residing, decoding: None })
}

/// Moves `load` on for `system`, without waiting: its residency polled, then, on the frame all of it is resident,
/// its lines copied out and their decode started on the warm-up pool, and on the frame that takes them, their
/// sounds added. `None` while it isn't done, then once whether they joined.
fn finish_voice_language<B: AudioBackend>(
    system: &mut AudioSystem<B>,
    load: &mut VoiceLoad,
    content: &mut Content,
    renderer: &mut Renderer,
    gpu: &GpuContext,
) -> Option<Result<bool, AppInitError>> {
    if let Some(residing) = &mut load.residing {
        if let Err(error) = content.poll_voice_language(residing)? {
            load.residing = None;
            return Some(Err(error));
        }
        // The residency keeps them resident through the read, which takes the chosen pack's tables alone.
        let held = load.residing.take()?;
        load.voices.voices = held.tables().to_vec();
        let read = match read_voice_language(system, &load.locale, &load.voices, content, held, renderer, gpu)
        {
            Ok(Some(read)) => read,
            Ok(None) => return Some(Ok(false)),
            Err(error) => return Some(Err(error)),
        };
        let (sender, decoding) = mpsc::channel();
        sapphire_jobs::spawn_warm_up(move || {
            let _ = sender.send(read.decode());
        });
        load.decoding = Some(decoding);
        return None;
    }
    let loaded = take_worker(&mut load.decoding, "decoding a voice language's lines panicked")?;
    Some(loaded.and_then(|loaded| join_voice_language(system, &load.locale, loaded)))
}

/// A voice language's lines on their way to the mixer (M6 U13b, [`DeviceAudio::begin_voice_language`]): made
/// resident through the asset server's asynchronous path, copied out on the frame that finds them so, and decoded
/// on the warm-up pool, as a [`SoundsLoad`]'s are. Dropping it drops what's on its way.
pub struct VoiceLoad {
    locale: String,
    /// The show's voice tables.
    voices: ShowSounds,
    /// Its loads in flight, until all are resident.
    residing: Option<VoiceResidency>,
    /// Its decode on the warm-up pool, after.
    decoding: Option<mpsc::Receiver<Result<Loaded, String>>>,
}

impl std::fmt::Debug for VoiceLoad {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VoiceLoad").field("locale", &self.locale).finish_non_exhaustive()
    }
}

impl VoiceLoad {
    /// The language it loads.
    #[must_use]
    pub fn locale(&self) -> &str {
        &self.locale
    }
}

/// Takes `locale`'s voice lines out of `system` and unmounts its pack (M6 U13b), before its files are deleted:
/// whether it had lines. The base language's stay.
fn remove_voice_language<B: AudioBackend>(
    system: &mut AudioSystem<B>,
    locale: &str,
    content: &mut Content,
) -> Result<bool, AppInitError> {
    if locale == BASE_VOICE_LANGUAGE {
        return Err(AppInitError::msg(format!("the base voice language {locale} stays")));
    }
    let had = system.remove_voice_lines(locale);
    content.unmount_voice_language(locale)?;
    Ok(had)
}

/// A zone's ambience cues on their way to a mixer that hadn't them (M6 U7, after its review): which zone's sounds
/// were last seen, the decode in flight, the frames left before a load that failed is tried again, and the wait
/// after the next failure.
struct ZoneCues {
    zone: Option<Arc<CookedZoneSounds>>,
    /// The sounds of the zones coming as last seen (M6 U7, line 51: `Scene::coming_sounds`): their cues are asked for
    /// with the zone's, so a trip's arrival has them.
    coming: Vec<Arc<CookedZoneSounds>>,
    /// Whether the thunder may be heard as last seen (M6 W8b, Z3: `Scene::may_thunder`): it is asked for with the
    /// zone's cues.
    strikes: bool,
    /// The ambience cues the mixer was given, sorted: what a pushed pack's reload holds as a zone's (M6 U12b).
    held: Vec<AssetId>,
    /// Those of them no zone followed names any more (M6 line 51), each let go of once no voice plays it, so a bed
    /// fading out fades to its end.
    leaving: Vec<AssetId>,
    decoding: Option<mpsc::Receiver<Result<Loaded, String>>>,
    wait: u32,
    backoff: u32,
}

impl ZoneCues {
    /// Following no zone yet, `held` (sorted) the ambience cues the load gave the mixer.
    const fn holding(held: Vec<AssetId>) -> Self {
        Self {
            zone: None,
            coming: Vec::new(),
            strikes: false,
            held,
            leaving: Vec::new(),
            decoding: None,
            wait: 0,
            backoff: ZONE_CUES_RETRY,
        }
    }

    /// A load that failed, or left some of the zone's cues out: wait, and wait twice as long after the next.
    fn failed(&mut self) {
        self.wait = self.backoff;
        self.backoff = (self.backoff * 2).min(ZONE_CUES_MOST_WAIT);
    }
}

/// The frames a zone's ambience waits, after its first load that failed or left some of its cues out, before the
/// cues still missing are asked for again: about five seconds at 60 frames a second. Each failure after doubles it.
const ZONE_CUES_RETRY: u32 = 300;

/// The longest wait between a zone's tries, about 30 seconds at 60 frames a second: a cue that never loads costs a
/// read and a log line that often while its zone is on stage, in case its pack is mounted later.
const ZONE_CUES_MOST_WAIT: u32 = 1_800;

/// The ambience's cues (M6 U7, M6 W8b): those each of `sounds` (the zone on stage's, and those of the zones coming,
/// line 51) names, and the weather's thunder ([`THUNDER_CUE`]) while the weather may strike, sorted, without repeats.
/// What `Scene::ambience_cues` names and [`follow_zone`] loads.
pub(crate) fn ambience_cues<'a>(
    sounds: impl IntoIterator<Item = &'a CookedZoneSounds>,
    strikes: bool,
) -> Vec<AssetId> {
    let mut cues: Vec<AssetId> = sounds.into_iter().flat_map(CookedZoneSounds::cues).collect();
    if strikes {
        cues.push(THUNDER_CUE);
    }
    cues.sort_unstable();
    cues.dedup();
    cues
}

/// Reads `missing`'s cues on this frame, as [`SoundsLoad::begin`] reads a show's (a few milliseconds, the frame a
/// zone arrives; the time is logged), and decodes them on the warm-up pool. They're read together, so a sound two of
/// them share is read once and held by one rule ([`sound_uses`]); if that read fails, each is read and decoded
/// alone, so one that can't be keeps none of the others from playing: each failure is logged, and the load is an
/// error only if none could be read, or none decoded.
fn begin_zone_cues(
    missing: &ShowSounds,
    content: &mut Content,
    renderer: &mut Renderer,
    gpu: &GpuContext,
) -> Result<mpsc::Receiver<Result<Loaded, String>>, AppInitError> {
    let reads = match read(missing, content, None, None, renderer, gpu) {
        Ok(read) => vec![read],
        Err(error) => {
            tracing::warn!(target: LOG_TARGET, %error, "a zone's ambience didn't read together: reading each cue alone");
            let mut reads = Vec::with_capacity(missing.ambience.len());
            for &cue in &missing.ambience {
                let one = ShowSounds { ambience: vec![cue], ..ShowSounds::default() };
                match read(&one, content, None, None, renderer, gpu) {
                    Ok(read) => reads.push(read),
                    Err(error) => {
                        tracing::warn!(target: LOG_TARGET, %cue, %error, "a zone's ambience cue didn't read")
                    }
                }
            }
            reads
        }
    };
    let took: Duration = reads.iter().map(|read| read.took).sum();
    tracing::info!(
        target: LOG_TARGET,
        cues = missing.ambience.len(),
        read = reads.len(),
        ?took,
        "a zone's ambience read on the frame"
    );
    if reads.is_empty() {
        return Err(AppInitError::msg("none of a zone's ambience cues could be read"));
    }
    let (sender, decoding) = mpsc::channel();
    sapphire_jobs::spawn_warm_up(move || {
        let _ = sender.send(decode_each(reads));
    });
    Ok(decoding)
}

/// Each of `reads` decoded, and what decoded joined in one: the failures logged, and an error only if none decoded.
fn decode_each(reads: Vec<Read>) -> Result<Loaded, String> {
    let mut joined: Option<Loaded> = None;
    let mut failed = None;
    for read in reads {
        match read.decode() {
            Ok(loaded) => {
                joined = Some(match joined.take() {
                    Some(joined) => joined.join(loaded),
                    None => loaded,
                });
            }
            Err(error) => {
                tracing::warn!(target: LOG_TARGET, %error, "a zone's ambience cue didn't decode");
                failed = Some(error);
            }
        }
    }
    joined.ok_or_else(|| failed.unwrap_or_else(|| "a zone's ambience had no cues to decode".to_owned()))
}

/// [`DeviceAudio::follow_zone`] for `system`, whose ambience's streamed cues are `streams`: the decode in flight
/// polled and, once done, added; then, if the zone on stage is another than the one last seen, `begin` asked for
/// the cues its sounds name that `system` hasn't, with the weather's thunder ([`THUNDER_CUE`]) while `strikes`
/// (M6 W8b, Z3: the stage's `Scene::may_thunder`, its weather's or a zone coming's), zone or none:
/// [`ambience_cues`], as `Scene::ambience_cues` names them; and those of the zones `coming` (M6 line 51,
/// `Scene::coming_sounds`), whose cues are asked for with its. Whether the thunder may be heard
/// turning, or which zones are coming, is seen as another zone arriving is, so a trip loads its zone's ambience and,
/// into a storm, the thunder while the zone comes, and its arrival asks for nothing more. A zone that arrives
/// while a decode is in flight is seen once it's added. A load that failed, or left some of the cues out, is logged
/// and tried again for the cues still missing after [`ZONE_CUES_RETRY`] frames, twice that after the next failure
/// and so on up to [`ZONE_CUES_MOST_WAIT`], or at once if another zone arrives, whose first wait is
/// [`ZONE_CUES_RETRY`] again. Allocates only on the frame a zone arrives or starts or stops coming, the weather turns
/// or cues land.
fn follow_zone<'a, B: AudioBackend>(
    system: &mut AudioSystem<B>,
    streams: &mut Vec<AssetId>,
    follow: &mut ZoneCues,
    sounds: Option<&'a Arc<CookedZoneSounds>>,
    coming: impl Iterator<Item = &'a Arc<CookedZoneSounds>> + Clone,
    strikes: bool,
    begin: impl FnOnce(ShowSounds) -> Result<mpsc::Receiver<Result<Loaded, String>>, AppInitError>,
) -> Result<(), AppInitError> {
    if let Some(decoding) = &follow.decoding {
        let loaded = match decoding.try_recv() {
            Ok(loaded) => loaded,
            Err(mpsc::TryRecvError::Empty) => return Ok(()),
            Err(mpsc::TryRecvError::Disconnected) => Err("decoding a zone's ambience panicked".to_owned()),
        };
        follow.decoding = None;
        match loaded {
            Ok(mut loaded) => {
                follow.held.extend(loaded.cues.iter().map(|(id, _, _)| *id));
                follow.held.sort_unstable();
                follow.held.dedup();
                let cues = loaded.cues.len();
                add_sounds(system, &mut loaded)?;
                *streams = streaming_ambience(system, &follow.held, &follow.leaving);
                tracing::info!(target: LOG_TARGET, cues, "a zone's ambience joined the mixer");
            }
            Err(error) => tracing::warn!(target: LOG_TARGET, %error, "a zone's ambience didn't load"),
        }
        // What was asked for before the zones followed changed is let go as it lands.
        let wanted = evict_unfollowed(system, streams, follow);
        let left_out = wanted.into_iter().any(|cue| system.cue_reach(cue).is_none());
        if left_out {
            follow.failed();
            tracing::warn!(target: LOG_TARGET, frames = follow.wait, "the ambience is missing cues: asked again after a wait");
        }
    }
    let_go_of_silent(system, streams, follow);
    // The wait over, what the zone still misses is asked for again.
    let mut again = false;
    if follow.wait > 0 {
        follow.wait -= 1;
        again = follow.wait == 0;
    }
    let same = strikes == follow.strikes
        && match (sounds, &follow.zone) {
            (Some(sounds), Some(seen)) => Arc::ptr_eq(sounds, seen),
            (None, None) => true,
            _ => false,
        }
        && coming.clone().count() == follow.coming.len()
        && coming.clone().zip(&follow.coming).all(|(coming, seen)| Arc::ptr_eq(coming, seen));
    if same && !again {
        return Ok(());
    }
    if !same {
        (follow.zone, follow.strikes, follow.wait, follow.backoff) =
            (sounds.cloned(), strikes, 0, ZONE_CUES_RETRY);
        follow.coming.clear();
        follow.coming.extend(coming.clone().cloned());
        evict_unfollowed(system, streams, follow);
    }
    let missing: Vec<AssetId> = ambience_cues(sounds.into_iter().chain(coming).map(Arc::as_ref), strikes)
        .into_iter()
        .filter(|&cue| system.cue_reach(cue).is_none())
        .collect();
    if !missing.is_empty() {
        match begin(ShowSounds { ambience: missing, ..ShowSounds::default() }) {
            Ok(decoding) => follow.decoding = Some(decoding),
            Err(error) => {
                follow.failed();
                tracing::warn!(target: LOG_TARGET, %error, frames = follow.wait, "a zone's ambience didn't read: asked again after a wait");
            }
        }
    }
    Ok(())
}

/// Sets the ambience cues `follow` holds that neither the zone on stage nor one coming names, nor the thunder while
/// the weather may strike, to leave the mixer (M6 line 51), and takes back those named again before they left; those
/// no voice plays leave at once ([`let_go_of_silent`]). What `follow` follows wants, sorted.
fn evict_unfollowed<B: AudioBackend>(
    system: &mut AudioSystem<B>,
    streams: &mut Vec<AssetId>,
    follow: &mut ZoneCues,
) -> Vec<AssetId> {
    let followed = follow.zone.iter().chain(&follow.coming).map(Arc::as_ref);
    let wanted = ambience_cues(followed, follow.strikes);
    let named = |cue: &AssetId| wanted.binary_search(cue).is_ok();
    let (held, leaving) = (&mut follow.held, &mut follow.leaving);
    leaving.retain(|&cue| {
        !named(&cue) || {
            held.push(cue);
            false
        }
    });
    held.retain(|&cue| {
        named(&cue) || {
            leaving.push(cue);
            false
        }
    });
    held.sort_unstable();
    let_go_of_silent(system, streams, follow);
    wanted
}

/// Takes the cues leaving that no voice plays any more out of the mixer and out of `streams` (M6 line 51): a
/// prefetched neighbour that wasn't gone to, or a zone left, holds nothing once its last voice has ended. Allocates
/// nothing ([`AudioSystem::remove_cue`]), on whichever frame that is.
fn let_go_of_silent<B: AudioBackend>(
    system: &mut AudioSystem<B>,
    streams: &mut Vec<AssetId>,
    follow: &mut ZoneCues,
) {
    while let Some(at) = follow.leaving.iter().position(|&cue| system.cue_voices(cue).0 == 0) {
        let cue = follow.leaving.swap_remove(at);
        streams.retain(|&stream| stream != cue);
        system.remove_cue(cue);
    }
}

/// What [`load`] loaded.
#[derive(Default)]
struct Loaded {
    cues: Vec<LoadedCue>,
    score: Option<LoadedScore>,
    voices: Vec<VoiceLines>,
    /// The lines left out of `voices` because their cue didn't load or their sound didn't decode (M6 Z3).
    lines_unloaded: u64,
    mix: Option<Mix>,
    /// The voice sounds' mouth curves, out of their sounds.
    mouths: HashMap<AssetId, MouthCurve>,
    /// The streamed sounds the asset server still holds a copy of ([`Read`]'s).
    kept: usize,
    /// The zone ambience's cues among `cues` (M6 U7), sorted: what a pushed pack's reload holds as a zone's.
    ambience: Vec<AssetId>,
}

impl Loaded {
    /// `other`'s cues, mouths and ambience cues joined to these: a zone's ambience, read and decoded a
    /// cue at a time ([`decode_each`]), which brings no score, voice lines or mix.
    fn join(mut self, other: Self) -> Self {
        self.cues.extend(other.cues);
        self.lines_unloaded += other.lines_unloaded;
        self.mouths.extend(other.mouths);
        self.kept += other.kept;
        self.ambience.extend(other.ambience);
        self.ambience.sort_unstable();
        self.ambience.dedup();
        self
    }

    /// Every sound, the cues' and then the stems'.
    fn sounds(&self) -> impl Iterator<Item = &Held> {
        let cues = self.cues.iter().flat_map(|(_, _, sounds)| sounds);
        cues.chain(self.score.iter().flat_map(|(_, _, stems)| stems)).map(|(_, held)| held)
    }
}

/// A sound as the mixer is given it (M6 U8b): decoded whole, or its cooked file to stream.
enum Held {
    Whole(DecodedSound),
    Streamed(Arc<Sound>),
}

/// A cue and those of its sounds no cue before it brought, held as they play.
type LoadedCue = (AssetId, Cue, Vec<(AssetId, Held)>);

/// A score and its stems, held as they play.
type LoadedScore = (AssetId, Score, Vec<(AssetId, Held)>);

/// A cue and those of its sounds no cue before it brought, read to decode or stream as they're used.
type ReadCue = (AssetId, Cue, Vec<(AssetId, Sound, SoundUse)>);

/// A score and its stems, read to stream or decode.
type ReadScore = (AssetId, Score, Vec<(AssetId, Sound, SoundUse)>);

/// The rate [`OfflineAudio`] mixes at: a phone's and most devices' own.
const OFFLINE_RATE: u32 = 48_000;

/// The most frames [`OfflineAudio::mix`] renders between fills of the streams' rings: a quarter of a stereo ring at
/// 48 kHz, so a voice at up to four times its rate never empties one.
const OFFLINE_BLOCK: usize = sapphire_audio::RING_SAMPLES / 2 / 4;

/// A fight's sound through the real mixer and no device (`--bench` with `--cues`, M2 Z1): the update a
/// frame pays, and the mix a phone pays on its callback, each measured where it happens, in a run that
/// must open no device.
pub struct OfflineAudio {
    system: AudioSystem<KiraBackend<OfflineOutput>>,
    random: CueRng,
    ambience_random: CueRng,
    score: Option<AssetId>,
    emitters: Vec<Emitter>,
    requests: Vec<CueRequest>,
    occlusion: Occlusion,
    ambience: Ambience,
    ambience_streams: Vec<AssetId>,
    zone_cues: ZoneCues,
    /// The weather's thunders asked of the mixer (M6 W8b), in all: [`Self::thunders_asked`].
    thunders: u64,
    /// One block of interleaved stereo samples, reused between renders.
    block: Vec<f32>,
    /// `--offline-audio`'s `--cue` (M6 U12b), as [`DeviceAudio`]'s.
    repeating: Option<Repeating>,
    desk: Desk,
}

impl OfflineAudio {
    /// Loads `sounds`, as the windowed app does for a fight.
    pub fn for_show(
        sounds: &ShowSounds,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<Self, AppInitError> {
        Self::with_loaded(load(sounds, content, renderer, gpu)?, sounds.score)
    }

    /// `--cue`'s cue through the real mixer and no device (`--offscreen --offline-audio`, M6 U12b), played as
    /// [`DeviceAudio::new`] plays it, at the character and again every `--cue-repeat`.
    pub fn for_cue(
        option: &CueOption,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<Self, AppInitError> {
        let sounds = ShowSounds { cues: vec![option.id], mix: Some(SHIPPED_MIX), ..ShowSounds::default() };
        let audio = Self::for_show(&sounds, content, renderer, gpu)?;
        Ok(Self { repeating: Some(Repeating::new(option)), ..audio })
    }

    fn with_loaded(loaded: Loaded, score: Option<AssetId>) -> Result<Self, AppInitError> {
        let zone_cues = ZoneCues::holding(loaded.ambience.clone());
        let Ok(mut backend) = KiraBackend::<OfflineOutput>::new(OFFLINE_RATE);
        backend.set_stream_start(start_stream_worker);
        let mut system = AudioSystem::new(backend);
        let desk = Desk::of(loaded.mix.as_ref());
        add_loaded(&mut system, loaded)?;
        let ambience_streams = streaming_ambience(&system, &zone_cues.held, &[]);
        Ok(Self {
            system,
            random: CueRng::new(CUE_SEED),
            ambience_random: CueRng::new(AMBIENCE_SEED),
            score,
            emitters: Vec::with_capacity(occlusion::MAX_MEASURED),
            requests: Vec::with_capacity(REQUESTS),
            occlusion: Occlusion::new(),
            ambience: Ambience::new(),
            ambience_streams,
            zone_cues,
            thunders: 0,
            block: vec![0.0; 2 * OFFLINE_BLOCK],
            repeating: None,
            desk,
        })
    }

    /// As [`DeviceAudio::said`].
    #[must_use]
    pub fn said(&self) -> Option<Said> {
        said(&self.system)
    }

    /// As [`DeviceAudio::heard`].
    #[must_use]
    pub fn heard(&self) -> Heard<'_> {
        Heard { said: said(&self.system), lines: self.system.heard_lines() }
    }

    /// One frame, `dt` seconds after the last, as [`DeviceAudio::update`] plays a fight's.
    pub fn update(&mut self, dt: f32, scene: SceneSound, fight: CueSounds<'_>) {
        if fight.started_over {
            self.system.stop_voices();
        }
        let due = self.repeating.as_mut().and_then(|repeating| repeating.due(dt));
        let requests = due.map(|cue| [CueRequest::new(cue, CueTarget::On(CHARACTER))]);
        let cues = requests.as_ref().map_or(fight.requests, |requests| requests.as_slice());
        self.desk.paused = fight.paused;
        let mut heard = Gathered {
            emitters: &mut self.emitters,
            requests: &mut self.requests,
            occlusion: &mut self.occlusion,
            ambience: &mut self.ambience,
            ambience_streams: &self.ambience_streams,
            thunders: &mut self.thunders,
        };
        let (parameters, starts) = heard.gather(&self.system, dt, &scene, &fight, cues);
        let frame = AudioFrame {
            world_time_scale: scene.world_time_scale.min(fight.world_time_scale),
            snapshots: fight.snapshots(),
            emitters: &self.emitters,
            cues: &self.requests[..starts],
            ambience: &self.requests[starts..],
            lines: fight.lines,
            speech: fight.speech,
            music: music(self.score, &fight),
            rooms: scene.rooms(),
            parameters,
            ..AudioFrame::new(dt, scene.listener)
        };
        self.system.set_voice_caps(voice_caps(scene.tier));
        self.system.set_reverb_slots(reverb_slots(scene.tier));
        self.system.update_apart(&frame, &mut self.random, &mut self.ambience_random);
    }

    /// As [`DeviceAudio::follow_zone`].
    pub fn follow_zone(
        &mut self,
        scene: &Scene,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<(), AppInitError> {
        self.follow_with(scene, |missing| begin_zone_cues(&missing, content, renderer, gpu))
    }

    /// [`Self::follow_zone`] with `begin` reading the cues missing, as a test lands them.
    fn follow_with(
        &mut self,
        scene: &Scene,
        begin: impl FnOnce(ShowSounds) -> Result<mpsc::Receiver<Result<Loaded, String>>, AppInitError>,
    ) -> Result<(), AppInitError> {
        let sounds = scene.sound().ambience;
        let strikes = scene.may_thunder();
        follow_zone(
            &mut self.system,
            &mut self.ambience_streams,
            &mut self.zone_cues,
            sounds.as_ref(),
            scene.coming_sounds(),
            strikes,
            begin,
        )
    }

    /// As [`DeviceAudio::set_voice_language`].
    pub fn set_voice_language(&mut self, locale: &str) -> bool {
        self.system.set_voice_language(locale)
    }

    /// As [`DeviceAudio::begin_voice_language`], through the same code.
    pub fn begin_voice_language(
        &self,
        locale: &str,
        sounds: &ShowSounds,
        content: &mut Content,
    ) -> Option<VoiceLoad> {
        begin_voice_language(&self.system, locale, sounds, content)
    }

    /// As [`DeviceAudio::finish_voice_language`], through the same code.
    pub fn finish_voice_language(
        &mut self,
        load: &mut VoiceLoad,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Option<Result<bool, AppInitError>> {
        finish_voice_language(&mut self.system, load, content, renderer, gpu)
    }

    /// As [`DeviceAudio::remove_voice_language`].
    pub fn remove_voice_language(
        &mut self,
        locale: &str,
        content: &mut Content,
    ) -> Result<bool, AppInitError> {
        remove_voice_language(&mut self.system, locale, content)
    }

    /// As [`DeviceAudio::voice_route`].
    #[must_use]
    pub fn voice_route(&self) -> &sapphire_audio::VoiceRoute {
        self.system.voice_route()
    }

    /// As [`DeviceAudio::set_volumes`].
    pub fn set_volumes(&mut self, volumes: Volumes) {
        self.system.set_volumes(volumes);
    }

    /// As [`DeviceAudio::set_mono`].
    pub fn set_mono(&mut self, mono: bool) {
        self.system.set_mono(mono);
    }

    /// As [`DeviceAudio::set_dynamic_range`]: an offline mix starts `Wide`, at home.
    pub fn set_dynamic_range(&mut self, range: DynamicRange) {
        self.system.set_dynamic_range(range);
    }

    /// As [`DeviceAudio::set_output_delay`]: with no device, the delay and the master's look-ahead are the whole of
    /// the latency.
    pub fn set_output_delay(&mut self, delay: Duration) {
        self.system.set_output_delay(delay);
    }

    /// Mixes `dt` seconds of sound, and says how long that took: the mixing alone, in blocks of at most 2,048
    /// frames, before each of which the audio-IO worker fills every stream's ring (M6 U8b). A
    /// render runs faster than real time, so the worker is given the time a device's pace would give it, which isn't
    /// the mix's.
    pub fn mix(&mut self, dt: f32) -> Duration {
        self.mix_with(dt, |_| {})
    }

    /// As [`Self::mix`], passing each rendered block of interleaved 48 kHz stereo to `hear` for inspection.
    /// The time spent in `hear` is excluded from the mixing time.
    pub fn mix_with(&mut self, dt: f32, mut hear: impl FnMut(&[f32])) -> Duration {
        let frames = dt * OFFLINE_RATE as f32;
        if !(0.0..usize::MAX as f32).contains(&frames) {
            return Duration::ZERO;
        }
        let mut frames = frames as usize;
        let backend = self.system.backend_mut();
        let mut took = Duration::ZERO;
        while frames > 0 {
            let count = frames.min(OFFLINE_BLOCK);
            let block = &mut self.block[..2 * count];
            // False with nothing streamed; a worker that died has ended its streams, which play silence.
            let _settled = backend.settle_streams();
            let stopwatch = Stopwatch::start();
            backend.output_mut().render_into(block);
            took += stopwatch.elapsed();
            hear(block);
            frames -= count;
        }
        took
    }

    /// The conversation sound and playhead heard at the last update, if any.
    #[must_use]
    pub fn speaking(&self) -> Option<sapphire_audio::Speaking> {
        self.system.speaking()
    }

    /// The master's look-ahead, as in [`DeviceAudio::mix_latency`].
    #[must_use]
    pub fn mix_latency(&self) -> Duration {
        self.system.mix_latency()
    }

    /// As [`DeviceAudio::thunders_asked`].
    #[must_use]
    pub fn thunders_asked(&self) -> u64 {
        self.thunders
    }

    /// What the mixer counted, with the occlusion measured and the ambience asked for beside it, as the device's.
    pub fn stats(&self) -> AudioStats {
        AudioStats {
            occlusion: self.occlusion.stats(),
            ambience: self.ambience.stats(),
            ..self.system.stats()
        }
    }
}

/// An error unless a run that must open no audio device, having asked `opens` times, opened none.
pub fn stayed_shut(opens: u64) -> Result<(), String> {
    if opens == 0 {
        return Ok(());
    }
    Err(format!("this run opened an audio device {opens} time(s), which offscreen runs must never do"))
}

#[cfg(test)]
mod ambience_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_results_arrive_once_even_after_disconnection() {
        let (send, recv) = mpsc::channel();
        let mut load = SoundsLoad { score: None, decoding: Some(recv) };
        assert!(load.take().is_none());
        send.send(Ok(Loaded::default())).unwrap();
        drop(send);
        assert!(matches!(load.take(), Some(Ok(_))));
        assert!(load.take().is_none());

        let (send, recv) = mpsc::channel();
        let mut opening = DeviceOpening { opening: Some(recv) };
        send.send(Err("device failed".to_owned())).unwrap();
        drop(send);
        assert!(matches!(opening.take(), Some(Err(error)) if error.to_string().contains("device failed")));
        assert!(opening.take().is_none());

        let (send, recv) = mpsc::channel::<Result<(), String>>();
        let mut recv = Some(recv);
        drop(send);
        assert!(matches!(take_worker(&mut recv, "disconnect"), Some(Err(_))));
        assert!(take_worker(&mut recv, "disconnect").is_none());
    }

    /// A cue the show's table or a score's stingers name is an effect's even when a zone's ambience names it too; a
    /// cue only the ambience names is a zone's, any other a line's (round 8's review of M6 U12b). This pins the rule
    /// alone: `read` seeds the zone's held cues by it, a path that needs content and a GPU.
    #[test]
    fn a_cue_the_table_and_a_zone_both_name_is_an_effects() {
        let [both, zone, sting, line] = [
            "5c0e0000-0000-4000-8000-0000000001b1",
            "5c0e0000-0000-4000-8000-0000000001b2",
            "5c0e0000-0000-4000-8000-0000000001b3",
            "5c0e0000-0000-4000-8000-0000000001b4",
        ]
        .map(AssetId::from_text);
        let sounds =
            ShowSounds { cues: vec![both], ambience: vec![both, zone, sting], ..ShowSounds::default() };
        let stingers = [sting];
        assert_eq!(cue_role(&sounds, &stingers, &both), CueRole::Effect);
        assert_eq!(cue_role(&sounds, &stingers, &sting), CueRole::Effect);
        assert_eq!(cue_role(&sounds, &stingers, &zone), CueRole::Ambience);
        assert_eq!(cue_role(&sounds, &stingers, &line), CueRole::Line);
    }

    #[test]
    fn an_effect_keeps_the_whole_sound_across_language_and_zone_loads() {
        use sapphire_assets::cue::CueNode;
        use sapphire_audio::MockBackend;
        let [sample, effect, other] = [1, 2, 3].map(|n| AssetId::from_bytes([n; 16]));
        let sound = Sound::from_vorbis(
            include_bytes!("../../../content/audio/generated/music/lantern_pad.ogg").to_vec(),
        )
        .unwrap();
        let decoded = sound.decode().unwrap();
        for role in [CueRole::Line, CueRole::Ambience] {
            let cue = |looped| Cue { play: CueNode::one_of(vec![sample]), looped, ..Cue::default() };
            let effect_cue = cue(false);
            let other_cue = cue(role == CueRole::Ambience);
            let combined = sound_uses_of([(CueRole::Effect, &effect_cue), (role, &other_cue)], None);
            let alone = sound_uses_of([(role, &other_cue)], None);
            assert!(Holding::of(&sound, alone.of_sound(sample)).streams());
            let together = Holding::of(&sound, combined.of_sound(sample)).streams();
            assert!(!together);
            for first in [true, false] {
                let mut system = AudioSystem::new(MockBackend::new());
                for is_effect in [first, !first] {
                    let (id, cue, held) = if is_effect {
                        (effect, effect_cue.clone(), Held::Whole(decoded.clone()))
                    } else {
                        (other, other_cue.clone(), Held::Streamed(Arc::new(sound.clone())))
                    };
                    let mut batch =
                        Loaded { cues: vec![(id, cue, vec![(sample, held)])], ..Loaded::default() };
                    add_sounds(&mut system, &mut batch).unwrap();
                    let streams = !is_effect && !first;
                    assert_eq!(system.streams_sound(sample), Some(streams || together));
                    assert_eq!(streaming_ambience(&system, &[other], &[]).contains(&other), streams);
                }
            }
        }
    }

    /// The one rule's table (line 29's review of M6 U12b): an effect wins over a zone's loop that shares its sound;
    /// a looped ambience cue's sound is a loop's and a one-shot's an effect's; a line's a line's; a stem a loop's.
    #[test]
    fn the_one_rule_holds_each_sound_by_what_uses_it() {
        use sapphire_assets::cue::CueNode;
        use sapphire_assets::score::{Phase, Segment, Stem};

        let [shared, bed, bird, take, stem] = [
            "5c0e0000-0000-4000-8000-0000000001a1",
            "5c0e0000-0000-4000-8000-0000000001a2",
            "5c0e0000-0000-4000-8000-0000000001a3",
            "5c0e0000-0000-4000-8000-0000000001a4",
            "5c0e0000-0000-4000-8000-0000000001a5",
        ]
        .map(AssetId::from_text);
        let cue = |sounds: Vec<AssetId>, looped: bool| Cue {
            play: CueNode::one_of(sounds),
            looped,
            ..Cue::default()
        };
        let (effect, loop_cue, one_shot, line) = (
            cue(vec![shared], false),
            cue(vec![shared, bed], true),
            cue(vec![bird], false),
            cue(vec![take], false),
        );
        let score = Score {
            tempo_bpm: 120.0,
            beats_per_bar: 4,
            segments: vec![Segment {
                name: "main".to_owned(),
                bars: 1,
                stems: vec![Stem { name: "pulse".to_owned(), sound: stem, intensity: Vec::new() }],
            }],
            phases: vec![Phase {
                name: "running".to_owned(),
                segment: "main".to_owned(),
                play: vec!["pulse".to_owned()],
            }],
            transitions: Vec::new(),
            intensity: None,
            fade_beats: 1.0,
            volume_db: 0.0,
        };
        let cues = [
            (CueRole::Effect, &effect),
            (CueRole::Ambience, &loop_cue),
            (CueRole::Ambience, &one_shot),
            (CueRole::Line, &line),
        ];
        let uses = sound_uses_of(cues, Some(&score));
        assert_eq!(uses.of_sound(shared), SoundUse::Effect, "an effect wins over a zone's loop");
        assert!(uses.shared(shared));
        assert_eq!(uses.of_sound(bed), SoundUse::Loop { lead_in: 0 }, "a looped ambience cue's sound loops");
        assert_eq!(uses.of_sound(bird), SoundUse::Effect, "a one-shot ambience cue's is an effect's");
        assert_eq!(uses.of_sound(take), SoundUse::Line);
        assert_eq!(uses.of_sound(stem), SoundUse::Loop { lead_in: 0 });
        assert!(!uses.shared(bed) && !uses.shared(take) && !uses.shared(stem));
        // A zone's loop alone, with no effect sharing it, is a loop's.
        let alone = sound_uses_of([(CueRole::Ambience, &loop_cue)], None);
        assert_eq!(alone.of_sound(shared), SoundUse::Loop { lead_in: 0 });
    }

    /// M6 U12a: the names the game sets are the names its code sets, by hash.
    #[test]
    fn the_parameters_the_game_sets_are_named_as_it_sets_them() {
        assert_eq!(
            GAME_PARAMETERS.iter().map(|name| Name::new(name)).collect::<Vec<_>>(),
            [sapphire_audio::SURFACE]
        );
    }

    /// M6 U10: a desktop plays at home's loudness and a phone at a portable's, louder.
    #[test]
    fn a_phone_plays_portable_and_a_desktop_home() {
        assert_eq!(output_profile(FormFactor::Desktop), OutputProfile::Home);
        assert_eq!(output_profile(FormFactor::Mobile), OutputProfile::Portable);
        assert!(OutputProfile::Portable.loudness_lufs() > OutputProfile::Home.loudness_lufs());
    }

    /// M6 U3: spec §5.15's caps, fewer down the tiers, and within what the mixer has room for.
    #[test]
    fn each_tier_keeps_to_its_voice_caps() {
        let tiers = [TierId::DesktopHigh, TierId::DesktopLow, TierId::MobileHigh, TierId::MobileLow];
        assert_eq!(tiers.map(reverb_slots), [2; 4]);
        let caps = tiers.map(voice_caps);
        assert_eq!(
            caps.map(|caps| (caps.real, caps.virtual_voices)),
            [(64, 256), (48, 256), (40, 192), (24, 128)]
        );
        assert!(caps.iter().all(|caps| caps.clamped() == *caps));
    }

    #[test]
    fn a_cue_is_named_or_the_error_lists_the_names() {
        assert_eq!(named_cue("swing"), Ok(CUES[2].1));
        let error = named_cue("hti").unwrap_err();
        for name in ["hti", "click", "hit", "swing"] {
            assert!(error.contains(name), "{error}");
        }
    }

    #[test]
    fn the_cue_table_matches_the_documents_sidecars() {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content/audio");
        for (name, id) in CUES {
            let sidecar = folder.join(format!("{name}.cue.ron.meta"));
            let text = std::fs::read_to_string(&sidecar).unwrap_or_else(|error| panic!("{name}: {error}"));
            assert!(text.contains(&id.to_string()), "{name}'s sidecar has another ID:\n{text}");
        }
        let text = std::fs::read_to_string(folder.join("game.mix.ron.meta")).unwrap();
        assert!(text.contains(&SHIPPED_MIX.to_string()), "the mix's sidecar has another ID:\n{text}");
        let text = std::fs::read_to_string(folder.join("ambience/thunder.cue.ron.meta")).unwrap();
        assert!(text.contains(&THUNDER_CUE.to_string()), "the thunder's sidecar has another ID:\n{text}");
    }

    /// A strike's thunder (M6 W8b) is heard by its distance: as loud as it is at the nearest a strike falls, then
    /// falling by the inverse distance law (6 dB a doubling) to the farthest, still well above silence there, on the
    /// ambience's bus. Its delay is the strike's distance over sound's speed (`sapphire_world`'s lightning tests).
    #[test]
    fn the_thunder_is_heard_by_its_strikes_distance() {
        use sapphire_world::weather::lightning::{FARTHEST, NEAREST};
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content/audio");
        let text = std::fs::read_to_string(folder.join("ambience/thunder.cue.ron")).unwrap();
        let cue = Cue::from_document(&text).expect("the thunder's cue reads");
        let attenuation = cue.attenuation.expect("placed where it fell");
        assert_eq!(attenuation.gain_db(NEAREST), 0.0, "the nearest strike at the cue's own level");
        let doubled = attenuation.gain_db(2.0 * NEAREST);
        assert!((doubled + 6.02).abs() < 0.01, "6 dB down a doubling: {doubled}");
        let farthest = attenuation.gain_db(FARTHEST);
        assert!((farthest - 20.0 * (NEAREST / FARTHEST).log10()).abs() < 0.01, "{farthest}");
        assert!(farthest > -20.0, "the farthest strike still heard: {farthest}");
        assert_eq!(cue.bus, sapphire_assets::cue::Bus::Ambience, "the weather's sounds' bus");
    }

    #[test]
    fn a_paused_game_asks_for_the_pause_snapshot() {
        assert_eq!(CueSounds::NONE.snapshots(), &[] as &[Name]);
        assert_eq!(CueSounds { paused: true, ..CueSounds::NONE }.snapshots(), &[PAUSE_SNAPSHOT]);
    }

    /// A boss's phase stands in only for `running`, so a game's flow saying `waiting` over a defeat, with the
    /// boss still up in its second phase, is heard as the flow says.
    #[test]
    fn a_boss_phase_stands_in_for_running_alone() {
        const SCORE: AssetId = AssetId::from_text("5c0e0000-0000-4000-8000-0000000000f0");
        let tolling = Name::new("tolling");
        let fight =
            |phase| CueSounds { music_phase: Some(phase), boss_phase: Some(tolling), ..CueSounds::NONE };
        let running = fight(RUNNING);
        assert_eq!(music(Some(SCORE), &running).and_then(|music| music.instead), Some(tolling));
        let waiting = fight("waiting");
        assert_eq!(
            music(Some(SCORE), &waiting).map(|music| (music.phase, music.instead)),
            Some(("waiting", None))
        );
        assert_eq!(music(None, &running), None, "no score, no music");
    }

    #[test]
    fn an_opened_device_fails_an_offscreen_run() {
        assert_eq!(stayed_shut(0), Ok(()));
        assert!(stayed_shut(1).unwrap_err().contains("audio device"));
    }

    /// A game's settings, as far as languages go.
    #[derive(Debug, Default, PartialEq, bevy_reflect::TypePath, serde::Serialize, serde::Deserialize)]
    #[type_path = "sapphire::stage_test"]
    #[serde(default)]
    struct Settings {
        locale: LocaleSettings,
    }

    impl sapphire_reflect::Versioned for Settings {
        const VERSION: u32 = 1;
    }

    /// M6 Z3's audio review: a frame of the most a fight hands over, every live voice's worth, with every thunder due
    /// fits the starts' room, so gathering it allocates nothing, even on the first such frame after a quiet one.
    #[test]
    fn a_frame_of_a_full_fight_and_every_thunder_allocates_nothing() {
        use sapphire_audio::MockBackend;

        let mut system = AudioSystem::new(MockBackend::new());
        let thunder = Cue::from_document(include_str!("../../../content/audio/ambience/thunder.cue.ron"))
            .expect("the shipped thunder");
        system.add_cue(THUNDER_CUE, thunder);
        assert!(system.cue_reach(THUNDER_CUE).is_some(), "the thunder is asked for");
        let hit = AssetId::from_text("5c0e0000-0000-4000-8000-0000000002b1");
        let fight = vec![CueRequest::new(hit, CueTarget::Flat); FIGHT_SOUNDS];
        let strike = Thunder { place: Vec3::new(40.0, 0.0, 0.0), distance: 40.0 };
        let scene = |thunders| SceneSound {
            listener: Listener::default(),
            world_time_scale: 1.0,
            character: Vec3::ZERO,
            hitstop: false,
            tier: TierId::DesktopHigh,
            rooms: None,
            rooms_origin: Vec3::ZERO,
            weather: WeatherAudio::default(),
            ambience: None,
            hour: 12.0,
            wetness: 0.0,
            seconds: 0.0,
            thunders,
        };
        let (mut emitters, mut requests) =
            (Vec::with_capacity(occlusion::MAX_MEASURED), Vec::with_capacity(REQUESTS));
        let (mut occlusion, mut ambience, mut thunders) = (Occlusion::new(), Ambience::new(), 0);
        let mut gathered = Gathered {
            emitters: &mut emitters,
            requests: &mut requests,
            occlusion: &mut occlusion,
            ambience: &mut ambience,
            ambience_streams: &[],
            thunders: &mut thunders,
        };
        // Warm, on a quiet frame.
        gathered.gather(&system, 1.0 / 60.0, &scene(Default::default()), &CueSounds::NONE, &[]);
        let full = scene([Some(strike); MAX_THUNDERS]);
        let ((_, starts), counts) = sapphire_core::alloc::count_in_scope(|| {
            gathered.gather(&system, 1.0 / 60.0, &full, &CueSounds::NONE, &fight)
        });
        assert_eq!(counts.allocations, 0, "the fight's {FIGHT_SOUNDS} and {MAX_THUNDERS} thunders fit");
        assert_eq!(starts, FIGHT_SOUNDS);
        assert_eq!(requests.len(), FIGHT_SOUNDS + MAX_THUNDERS);
        assert_eq!(thunders, MAX_THUNDERS as u64);
    }

    /// M6 Z3 (plan §3, "Voice languages": per line): a line whose sound is cut short, so it won't decode, is left out
    /// of its table and falls back alone, counted, while the rest of its language speaks. In the base language the
    /// mixer still opens, and that line is its caption alone. An effect's sound that won't decode stays an error, a
    /// score's stinger's too, even where a line speaks by the same cue.
    #[test]
    fn a_line_whose_sound_wont_decode_falls_back_alone() {
        use sapphire_assets::cue::{Bus, CueNode, HitstopResponse};
        use sapphire_assets::voice::VoiceLine;
        use sapphire_audio::{LineKey, Spoken};

        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content/vo/en/perfect-dodge.ogg");
        // Under a second, so a line's take is held whole and decoded at the load.
        let whole = Sound::from_vorbis(std::fs::read(path).unwrap()).unwrap();
        let cut = Sound { vorbis: whole.vorbis[..whole.vorbis.len() / 2].to_vec(), ..whole.clone() };
        assert!(cut.decode().is_err(), "a take cut short won't decode to its cooked length");
        let [en_dodge, en_swap, ja_dodge, ja_swap] = [
            "5c0e0000-0000-4000-8000-0000000002a1",
            "5c0e0000-0000-4000-8000-0000000002a2",
            "5c0e0000-0000-4000-8000-0000000002a3",
            "5c0e0000-0000-4000-8000-0000000002a4",
        ]
        .map(AssetId::from_text);
        let tables =
            [("en", en_dodge, en_swap), ("ja", ja_dodge, ja_swap)].map(|(locale, dodge, swap)| VoiceLines {
                locale: locale.to_owned(),
                lines: vec![
                    VoiceLine { key: "perfect-dodge".to_owned(), cue: dodge },
                    VoiceLine { key: "swap-in".to_owned(), cue: swap },
                ],
            });
        // Each line its own cue and take; `broken`'s takes cut short. `effects` are the show's and `stingers` the
        // score's, not a line's alone.
        let read = |broken: &[AssetId], effects: &[AssetId], stingers: &[AssetId]| {
            let cues = [en_dodge, en_swap, ja_dodge, ja_swap].map(|id| {
                let take = id.sub_asset("take");
                let cue = Cue {
                    play: CueNode::one_of(vec![take]),
                    attenuation: None,
                    bus: Bus::Voice,
                    hitstop: HitstopResponse::Ignore,
                    ..Cue::default()
                };
                let sound = if broken.contains(&id) { cut.clone() } else { whole.clone() };
                (id, cue, vec![(take, sound, SoundUse::Line)])
            });
            let show = ShowSounds { cues: effects.to_vec(), ..ShowSounds::default() };
            let line_cues = lines_alone(&show, stingers, [en_dodge, en_swap, ja_dodge, ja_swap].into_iter());
            Read {
                cues: cues.to_vec(),
                score: None,
                voices: tables.to_vec(),
                line_cues,
                lines_unloaded: 0,
                mix: None,
                kept: 0,
                ambience: Vec::new(),
                took: Duration::ZERO,
            }
        };
        let (dodge, swap) = (LineKey::of("perfect-dodge"), LineKey::of("swap-in"));

        // A downloaded language's broken take: its other line is spoken in it, the broken one in the base.
        let loaded = read(&[ja_swap], &[], &[]).decode().expect("a line that won't decode is no error");
        let mut audio = OfflineAudio::with_loaded(loaded, None).expect("the mixer opens");
        assert!(audio.set_voice_language("ja"));
        let route = audio.voice_route();
        assert_eq!(route.line(dodge), Spoken::Chosen(ja_dodge));
        assert_eq!(route.line(swap), Spoken::Base(en_swap), "this line alone falls back");
        assert_eq!(audio.stats().lines_unloaded, 1);

        // The base language's: the mixer opens, its other line is spoken, and the broken one is its caption alone.
        let loaded = read(&[en_swap], &[], &[]).decode().expect("a line that won't decode is no error");
        let audio = OfflineAudio::with_loaded(loaded, None).expect("the mixer opens");
        let route = audio.voice_route();
        assert_eq!(route.language(), Some("en"));
        assert_eq!(route.line(dodge), Spoken::Chosen(en_dodge));
        assert_eq!(route.line(swap), Spoken::Unvoiced, "neither the chosen nor the base language has it");
        assert_eq!(audio.stats().lines_unloaded, 1);

        // The same take where an effect plays it too is a build's fault, a score's stinger as much as the show's.
        let take = en_swap.sub_asset("take").to_string();
        let error = read(&[en_swap], &[en_swap], &[]).decode().err();
        assert!(error.is_some_and(|error| error.contains(&take)), "an effect's");
        let error = read(&[en_swap], &[], &[en_swap]).decode().err();
        assert!(error.is_some_and(|error| error.contains(&take)), "a stinger's");
    }

    /// M6 Z3 (plan §3, "Voice languages": per line), through the stage's load from packs: a voice table naming a
    /// line whose cue is in no pack, whose take is cut short or whose take's cooked bytes are damaged, loads, and
    /// only that line falls back, counted. The base language's at the mixer's opening, which still opens; a
    /// downloaded language's as it joins, which still joins, its residency settling on the lines that won't load,
    /// which its read leaves out as they are, loading nothing again.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_line_that_wont_load_falls_back_alone_in_the_base_and_a_downloaded_language() {
        use sapphire_assets::cue::{Bus, CueNode, HitstopResponse};
        use sapphire_assets::pack::{Codec, PackAsset, write_pack};
        use sapphire_assets::voice::{VoiceLine, pack_name};
        use sapphire_assets::{AssetKind, MemoryPackSource};
        use sapphire_audio::{LineKey, Spoken};
        use sapphire_render::RenderSettings;

        let id = |n: u8| AssetId::from_bytes([0x5c, 0x0e, n, 0, 0, 0, 0x40, 0, 0x80, 0, 0, 0, 0, 0, 0, 0x2b]);
        let (en_table, ja_table) = (id(1), id(2));
        let [en_dodge, en_swap, en_greet, en_lost] = [id(3), id(4), id(5), id(6)];
        let [ja_dodge, ja_swap, ja_greet] = [id(7), id(8), id(9)];
        let (en_damaged, ja_damaged) = (id(10), id(11));
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content/vo/en/perfect-dodge.ogg");
        let whole = Sound::from_vorbis(std::fs::read(path).unwrap()).unwrap();
        let cut = Sound { vorbis: whole.vorbis[..whole.vorbis.len() / 2].to_vec(), ..whole.clone() };
        // Each with what it references as its dependencies, as a cook packs it: the table its cues, a cue its take.
        let encode = |id, kind: AssetKind, bytes: &[u8]| {
            let dependencies = kind.references(bytes).unwrap();
            PackAsset::encode(id, kind, Codec::Lz4, bytes, dependencies, 3).unwrap()
        };
        // A line's cue and its take, the take whole unless it's `cut`.
        let line = |cue: AssetId, sound: &Sound| {
            let take = cue.sub_asset("take");
            let played = Cue {
                play: CueNode::one_of(vec![take]),
                attenuation: None,
                bus: Bus::Voice,
                hitstop: HitstopResponse::Ignore,
                ..Cue::default()
            };
            [
                encode(cue, AssetKind::Cue, &played.to_cooked().unwrap()),
                encode(take, AssetKind::Sound, &sound.to_cooked().unwrap()),
            ]
        };
        let table = |id, locale: &str, lines: &[(&str, AssetId)]| {
            let lines = VoiceLines {
                locale: locale.to_owned(),
                lines: lines.iter().map(|&(key, cue)| VoiceLine { key: key.to_owned(), cue }).collect(),
            };
            encode(id, AssetKind::VoiceLines, &lines.to_cooked().unwrap())
        };
        let (dodge, swap, greet, lost, damaged) =
            ("perfect-dodge", "swap-in", "guide-greet", "lost-line", "damaged-take");
        let source = MemoryPackSource::new();
        source.insert(sapphire_assets::sound::AUDIO_PACK, write_pack(Vec::new()).unwrap());
        // English, the base: `lost`'s cue is in no pack.
        let mut en = vec![table(
            en_table,
            "en",
            &[(dodge, en_dodge), (swap, en_swap), (greet, en_greet), (lost, en_lost), (damaged, en_damaged)],
        )];
        en.extend([en_dodge, en_swap, en_greet, en_damaged].into_iter().flat_map(|cue| line(cue, &whole)));
        source.insert(&pack_name("en"), write_pack(en).unwrap());
        // Japanese, downloaded: `swap`'s cue is in no pack, `greet`'s take is cut short, so it won't decode at the
        // stage, and `damaged`'s take's cooked bytes are, so it fails in the asset server, and its cue with it.
        let mut ja = vec![table(
            ja_table,
            "ja",
            &[(dodge, ja_dodge), (swap, ja_swap), (greet, ja_greet), (damaged, ja_damaged)],
        )];
        ja.extend(line(ja_dodge, &whole));
        ja.extend(line(ja_greet, &cut));
        let [cue, _] = line(ja_damaged, &whole);
        let mut bytes = whole.to_cooked().unwrap().into_vec();
        bytes.truncate(bytes.len() / 2);
        let take =
            PackAsset::encode(ja_damaged.sub_asset("take"), AssetKind::Sound, Codec::Lz4, &bytes, vec![], 3);
        ja.extend([cue, take.unwrap()]);
        source.insert(&pack_name("ja"), write_pack(ja).unwrap());
        let mut content = crate::content::new_renderer_tests::content_over(source);
        let gpu = crate::headless_gpu().expect("a device");
        let mut renderer =
            Renderer::new(&gpu, sapphire_rhi::wgpu::TextureFormat::Rgba8UnormSrgb, RenderSettings::default())
                .unwrap();

        let sounds = ShowSounds { voices: vec![en_table, ja_table], ..ShowSounds::default() };
        let mut audio = OfflineAudio::for_show(&sounds, &mut content, &mut renderer, &gpu)
            .expect("the base's broken line");
        let line_of = |audio: &OfflineAudio, key| audio.voice_route().line(LineKey::of(key));
        assert!(!audio.voice_route().has("ja"), "not chosen, so not mounted");
        assert_eq!(line_of(&audio, dodge), Spoken::Chosen(en_dodge));
        assert_eq!(line_of(&audio, lost), Spoken::Unvoiced, "the base's broken line is its caption alone");
        assert_eq!(audio.stats().lines_unloaded, 1);

        let failures = content.stats().failures;
        let mut load = audio.begin_voice_language("ja", &sounds, &mut content).expect("not added yet");
        let mut joined = None;
        for _ in 0..2_000 {
            content.update(&mut renderer, &gpu);
            joined = audio.finish_voice_language(&mut load, &mut content, &mut renderer, &gpu);
            if joined.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(joined.expect("done").expect("a downloaded language's broken lines"), "joined");
        // The damaged take and its cue failed twice each in the residency, which waits on nothing: with the table,
        // then as it asked for the cue, which tries a failed asset again. The read leaves the cue out as the
        // residency settled it, not loaded again, which would wait on the frame (the asset server's `finish`, which
        // drains the whole upload queue) for both to fail a third time (6 before M6 Z3's second round).
        assert_eq!(content.stats().failures - failures, 4, "nothing loaded again as it joins");
        assert!(audio.set_voice_language("ja"));
        assert_eq!(line_of(&audio, dodge), Spoken::Chosen(ja_dodge));
        assert_eq!(line_of(&audio, swap), Spoken::Base(en_swap), "a cue in no pack falls back alone");
        assert_eq!(line_of(&audio, greet), Spoken::Base(en_greet), "a take cut short falls back alone");
        assert_eq!(line_of(&audio, damaged), Spoken::Base(en_damaged), "a damaged take falls back alone");
        assert_eq!(line_of(&audio, lost), Spoken::Unvoiced);
        assert_eq!(audio.stats().lines_unloaded, 4, "the base's one and the download's three");
    }

    #[test]
    fn the_voice_language_survives_a_save_apart_from_the_texts() {
        use sapphire_assets::cue::{Bus, CueNode, HitstopResponse};
        use sapphire_assets::voice::VoiceLine;
        use sapphire_audio::{LineKey, MockBackend, MockCall};
        use sapphire_save::{SettingsFile, SettingsOutcome};

        let dir = std::env::temp_dir().join(format!("sapphire_stage_voice_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = SettingsFile::<Settings>::new(&dir, "settings", sapphire_platform::durable_replace);
        let chosen = Settings { locale: LocaleSettings { text: "en".to_owned(), voice: "ja".to_owned() } };
        file.write(&file.snapshot(&chosen).unwrap()).unwrap();
        let loaded = file.load();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(matches!(loaded.outcome, SettingsOutcome::Read), "{:?}", loaded.outcome);
        assert_eq!(loaded.value, chosen, "English menus over Japanese voices, as saved");

        // A fight with the line in both languages, each its own cue and sound.
        let ids = ["5c0e0000-0000-4000-8000-0000000000e0", "5c0e0000-0000-4000-8000-0000000000e1"];
        let [english, japanese] = ids.map(AssetId::from_text);
        let sound = DecodedSound { sample_rate: 48_000, channels: 1, samples: vec![0.25; 480] };
        let line = |id| {
            let cue = Cue {
                play: CueNode::one_of(vec![id]),
                volume_db: [0.0, 0.0],
                pitch: [1.0, 1.0],
                attenuation: None,
                bus: Bus::Voice,
                hitstop: HitstopResponse::Ignore,
                ..Cue::default()
            };
            (id, cue, vec![(id, Held::Whole(sound.clone()))])
        };
        let voices = [("en", english), ("ja", japanese)].map(|(locale, cue)| VoiceLines {
            locale: locale.to_owned(),
            lines: vec![VoiceLine { key: "perfect-dodge".to_owned(), cue }],
        });
        let mut system = AudioSystem::new(MockBackend::new());
        let fight = Loaded {
            cues: vec![line(english), line(japanese)],
            score: None,
            voices: voices.to_vec(),
            lines_unloaded: 0,
            mix: None,
            mouths: HashMap::new(),
            kept: 0,
            ambience: Vec::new(),
        };
        add_loaded(&mut system, fight).unwrap();
        assert_eq!(system.voice_route().language(), Some("en"), "the default until the player's is read");
        assert_eq!(
            system.voice_route().base_language(),
            Some(BASE_VOICE_LANGUAGE),
            "a missing line's stand-in"
        );

        assert!(system.set_voice_language(&loaded.value.locale.voice));
        let dodge = [LineRequest { line: LineKey::of("perfect-dodge"), target: CueTarget::Flat }];
        let frame = AudioFrame { lines: &dodge, ..AudioFrame::new(1.0 / 60.0, Listener::default()) };
        system.backend_mut().take_calls();
        system.update(&frame, &mut CueRng::new(1));
        let spoken = system.backend().calls().iter().find_map(|call| match *call {
            MockCall::StartVoice { sound, .. } => Some(sound),
            _ => None,
        });
        assert_eq!(spoken, Some(japanese), "the line is in the voice language, not the text's");
        assert_eq!(loaded.value.locale.text, "en");
    }

    /// M5 C6, through the real mixer with no device: a conversation's voiced line, the committed `guide_greet`
    /// with its cooked curve, sounds from the frame that asks for it, its mouth is read at the voice's own
    /// playhead as it's heard, the master's look-ahead behind it (M6 U15), and the curve's loudest moment is the
    /// mix's within a frame. A pause holds both. With the player's audio delay (M6 U15) the mouth waits for it too,
    /// frame by frame against the curve, shut until the line's first frame is heard and on past its voice's end.
    #[test]
    fn a_conversations_voice_plays_where_its_line_says_and_its_mouth_keeps_time() {
        use sapphire_assets::cue::{Bus, CueNode, HitstopResponse};
        use sapphire_assets::voice::VoiceLine;
        use sapphire_audio::LineKey;

        const DT: f32 = 1.0 / 60.0;
        const ASKED: usize = 10;
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content/vo/en/guide_greet.ogg");
        let sound = Sound::from_vorbis(std::fs::read(path).unwrap()).unwrap().with_mouth().unwrap();
        let curve = sound.mouth.clone().unwrap();
        let [sound_id, cue_id] =
            ["5c0e0000-0000-4000-8000-0000000000c6", "5c0e0000-0000-4000-8000-0000000000c7"]
                .map(AssetId::from_text);
        let cue = Cue {
            play: CueNode::one_of(vec![sound_id]),
            volume_db: [-4.0, -4.0],
            pitch: [1.0, 1.0],
            attenuation: None,
            bus: Bus::Voice,
            hitstop: HitstopResponse::Ignore,
            ..Cue::default()
        };
        let decoded = sound.decode().unwrap();
        let length = curve.frames.len();
        let scene = SceneSound {
            listener: Listener::default(),
            world_time_scale: 1.0,
            character: Vec3::ZERO,
            hitstop: false,
            tier: TierId::DesktopHigh,
            rooms: None,
            rooms_origin: Vec3::ZERO,
            weather: WeatherAudio::default(),
            ambience: None,
            hour: 0.0,
            wetness: 0.0,
            seconds: 0.0,
            thunders: Default::default(),
        };
        // Each frame: what the mouth read after the update, and the mix's power over the frame after it, for a
        // line asked for from `ASKED` on and held over `held`.
        let streamed = Arc::new(Sound { mouth: None, ..sound.clone() });
        let play_as = |held: std::ops::Range<usize>, stream: bool, delay: Duration| {
            let sound =
                if stream { Held::Streamed(Arc::clone(&streamed)) } else { Held::Whole(decoded.clone()) };
            let loaded = Loaded {
                cues: vec![(cue_id, cue.clone(), vec![(sound_id, sound)])],
                score: None,
                voices: vec![VoiceLines {
                    locale: "en".to_owned(),
                    lines: vec![VoiceLine { key: "guide_greet".to_owned(), cue: cue_id }],
                }],
                lines_unloaded: 0,
                mix: None,
                mouths: HashMap::from([(sound_id, curve.clone())]),
                kept: 0,
                ambience: Vec::new(),
            };
            let mut audio = OfflineAudio::with_loaded(loaded, None).unwrap();
            audio.set_output_delay(delay);
            let mut heard = Vec::new();
            for frame in 0..ASKED + length + held.len() + 30 {
                let speech = (frame >= ASKED).then(|| SpeechRequest {
                    line: LineKey::of("guide_greet"),
                    serial: 1,
                    target: CueTarget::Flat,
                    held: held.contains(&frame),
                });
                audio.update(DT, scene.clone(), CueSounds { speech, ..CueSounds::NONE });
                let said = audio.said();
                audio.mix(DT);
                let samples = (DT * OFFLINE_RATE as f32) as usize * 2;
                let power =
                    audio.block[..samples].iter().map(|&sample| f64::from(sample).powi(2)).sum::<f64>();
                heard.push((said, power / samples as f64));
            }
            assert_eq!(audio.stats().streams.underruns, 0);
            let latency = audio.stats().latency;
            assert_eq!(
                (latency.device, latency.delay),
                (Duration::ZERO, delay),
                "no device: the mix and the delay"
            );
            (heard, latency.total().as_secs_f32())
        };
        let play = |held| play_as(held, false, Duration::ZERO);
        let (heard, latency) = play(0..0);
        assert!(latency > 0.0 && latency < DT, "the master's look-ahead alone: {latency}");
        // M6 U8b: streamed, as the game holds a line, it's the same mouth and the same mix, frame for frame.
        assert!(play_as(0..0, true, Duration::ZERO).0 == heard, "a streamed line plays as the decoded one");
        // The line starts with a little silence, so the mix is first heard that far after the asking.
        let lead =
            decoded.samples.iter().position(|&sample| sample != 0.0).unwrap() / decoded.channels as usize;
        let lead = lead * sapphire_assets::mouth::MOUTH_RATE as usize / decoded.sample_rate as usize;
        let first = heard.iter().position(|&(_, power)| power > 0.0).unwrap();
        assert!(
            (ASKED + lead).abs_diff(first) <= 1,
            "the voice sounds from frame {first}, asked at {ASKED} with {lead} frames of silence first"
        );
        // Frame by frame, the mouth is the curve the latency behind the playhead, and played out, it's shut.
        let keeps_time = |heard: &[(Option<Said>, f64)], latency: f32| {
            assert!(heard[..ASKED].iter().all(|(said, _)| said.is_none()));
            let lag = (latency / DT) as usize;
            for (frame, (said, _)) in heard.iter().enumerate().skip(ASKED).take(length - 2 + lag) {
                let said = said.unwrap_or_else(|| panic!("frame {frame} says nothing"));
                assert_eq!(said.serial, 1);
                // The playhead is a sum of frames' seconds, so it may be an ulp from a product of them.
                let expected = curve.at((frame - ASKED) as f32 * DT - latency);
                let near = |a: f32, b: f32| (a - b).abs() < 1e-3;
                assert!(near(said.mouth.open, expected.open), "frame {frame}: {said:?} against {expected:?}");
                assert!(
                    said.mouth.visemes.iter().zip(expected.visemes).all(|(&a, b)| near(a, b)),
                    "frame {frame}"
                );
            }
            assert!(heard.last().unwrap().0.is_none(), "played out, the mouth's shut");
        };
        keeps_time(&heard, latency);
        let loudest = |of: &dyn Fn(usize) -> f64| {
            (ASKED..heard.len()).max_by(|&a, &b| of(a).total_cmp(&of(b))).unwrap()
        };
        let mouth_peak = loudest(&|frame| heard[frame].0.map_or(0.0, |said| f64::from(said.mouth.open)));
        let mix_peak = loudest(&|frame| heard[frame].1);
        assert!(
            mouth_peak.abs_diff(mix_peak) <= 1,
            "the mouth peaks at frame {mouth_peak}, the mix at {mix_peak}"
        );

        // M6 U15: with a Bluetooth output's audio delay, the mouth waits for it, so it peaks that much after the mix
        // leaves (no device here: what's heard is the mix, the delay later), shut until the line's first frame is
        // heard and moving for the delay past its voice's end.
        const DELAY: Duration = Duration::from_millis(120);
        let (delayed, delayed_latency) = play_as(0..0, false, DELAY);
        assert!((delayed_latency - latency - DELAY.as_secs_f32()).abs() < 1e-6, "{delayed_latency}");
        keeps_time(&delayed, delayed_latency);
        let lag = (DELAY.as_secs_f32() / DT).round() as usize;
        let shut = |said: &Option<Said>| said.is_some_and(|said| said.mouth == MouthSample::CLOSED);
        assert!(delayed[ASKED..ASKED + lag].iter().all(|(said, _)| shut(said)), "shut until it's heard");
        let delayed_peak = loudest(&|frame| delayed[frame].0.map_or(0.0, |said| f64::from(said.mouth.open)));
        assert!(
            delayed_peak.abs_diff(mix_peak + lag) <= 1,
            "the mouth peaks at frame {delayed_peak}, the mix at {mix_peak}, {lag} frames before"
        );
        let last =
            |heard: &[(Option<Said>, f64)]| heard.iter().rposition(|(said, _)| said.is_some()).unwrap();
        assert!(last(&delayed).abs_diff(last(&heard) + lag) <= 1, "and moves the delay past the voice's end");

        // Again, held by a pause partway: the mouth stays where the voice stopped, the mix falls silent, and
        // both go on from there. The voice plays on through its freeze's fade, and so does the mouth (M6 U2,
        // fixed after its review), so it stops `STOP_FADE` past where the pause found it.
        const HELD: std::ops::Range<usize> = ASKED + 30..ASKED + 50;
        let (paused, _) = play(HELD);
        assert!(play_as(HELD, true, Duration::ZERO).0 == paused, "and held by a pause too");
        assert_eq!(paused[HELD.start].0.unwrap().mouth, heard[HELD.start].0.unwrap().mouth);
        let faded = sapphire_audio::STOP_FADE.as_secs_f32();
        let near = |said: MouthSample, at: f32| {
            let expected = curve.at(at);
            let near = |a: f32, b: f32| (a - b).abs() < 1e-3;
            near(said.open, expected.open)
                && said.visemes.iter().zip(expected.visemes).all(|(&a, b)| near(a, b))
        };
        // Heard the master's look-ahead late: a frame on.
        let at_pause = paused[HELD.start + 2].0.unwrap().mouth;
        assert!(near(at_pause, (HELD.start - ASKED) as f32 * DT + faded), "{at_pause:?}");
        for (frame, (said, _)) in paused.iter().enumerate().take(HELD.end).skip(HELD.start + 2) {
            assert_eq!(said.unwrap().mouth, at_pause, "frame {frame}");
        }
        assert!(
            paused[HELD.start + 5..HELD.end].iter().all(|&(_, power)| power == 0.0),
            "a held voice is silent"
        );
        let after = HELD.end + 1;
        let resumed = paused[after].0.unwrap().mouth;
        assert!(near(resumed, (after - HELD.len() - ASKED) as f32 * DT + faded - latency), "{resumed:?}");

        // M6 U15, after its reviews: held at a real delay, the mouth holds as late as the sound is heard: until the
        // pause is heard, the delay after it begins, every frame is the unpaused line's at that delay (which keeps
        // to the curve the delay behind); then held where the pause caught the line for the hold's length, the delay
        // late, and on the curve the delay behind again once the resumed voice is heard.
        let (paused_late, late_latency) = play_as(HELD, false, DELAY);
        let late = (late_latency / DT) as usize;
        for (frame, ((said, _), (unpaused, _))) in
            paused_late.iter().zip(&delayed).enumerate().take(HELD.start + late + 1)
        {
            assert_eq!(said, unpaused, "frame {frame}: nothing moves before the pause is heard");
        }
        for (frame, (said, _)) in
            paused_late.iter().enumerate().take(HELD.end + late).skip(HELD.start + late + 3)
        {
            assert_eq!(said.unwrap().mouth, at_pause, "frame {frame}: held the delay late");
        }
        assert_ne!(paused_late[HELD.start + 2].0.unwrap().mouth, at_pause, "not held before it's heard");
        let after_late = HELD.end + late + 2;
        let resumed_late = paused_late[after_late].0.unwrap().mouth;
        assert!(
            near(resumed_late, (after_late - HELD.len() - ASKED) as f32 * DT + faded - late_latency),
            "resumed, the delay late: {resumed_late:?}"
        );
    }

    /// M6 U9: the fight's frame parameters reach the mixer with its music ask, so a score's stems follow its
    /// intensity. A stem 24 dB down at none and whole at 1, a second at each: the mix is that much louder at 1.
    #[test]
    fn the_music_ask_carries_the_frame_parameters() {
        use sapphire_assets::cue::CurvePoint;
        use sapphire_assets::score::{Intensity, Phase, Segment, Stem};
        use sapphire_audio::ParameterValue;

        const DT: f32 = 1.0 / 60.0;
        let [score_id, stem_id] =
            ["5c0e0000-0000-4000-8000-0000000000c8", "5c0e0000-0000-4000-8000-0000000000c9"]
                .map(AssetId::from_text);
        let follows = vec![CurvePoint { at: 0.0, value: -24.0 }, CurvePoint { at: 1.0, value: 0.0 }];
        let score = Score {
            tempo_bpm: 120.0,
            beats_per_bar: 4,
            segments: vec![Segment {
                name: "main".to_owned(),
                bars: 1,
                stems: vec![Stem { name: "pulse".to_owned(), sound: stem_id, intensity: follows }],
            }],
            phases: vec![Phase {
                name: RUNNING.to_owned(),
                segment: "main".to_owned(),
                play: vec!["pulse".to_owned()],
            }],
            transitions: Vec::new(),
            intensity: Some(Intensity { on: "intensity".to_owned(), default: 0.0 }),
            fade_beats: 1.0,
            volume_db: 0.0,
        };
        let stem = DecodedSound {
            sample_rate: OFFLINE_RATE,
            channels: 1,
            samples: vec![0.1; 2 * OFFLINE_RATE as usize],
        };
        let scene = SceneSound {
            listener: Listener::default(),
            world_time_scale: 1.0,
            character: Vec3::ZERO,
            hitstop: false,
            tier: TierId::DesktopHigh,
            rooms: None,
            rooms_origin: Vec3::ZERO,
            weather: WeatherAudio::default(),
            ambience: None,
            hour: 0.0,
            wetness: 0.0,
            seconds: 0.0,
            thunders: Default::default(),
        };
        let power_at = |intensity: f32| {
            let loaded = Loaded {
                cues: Vec::new(),
                score: Some((score_id, score.clone(), vec![(stem_id, Held::Whole(stem.clone()))])),
                voices: Vec::new(),
                lines_unloaded: 0,
                mix: None,
                mouths: HashMap::new(),
                kept: 0,
                ambience: Vec::new(),
            };
            let mut audio = OfflineAudio::with_loaded(loaded, Some(score_id)).unwrap();
            let parameters =
                FrameParameters::NONE.with(Name::new("intensity"), ParameterValue::Number(intensity));
            let mut power = 0.0;
            for frame in 0..60 {
                let fight = CueSounds { music_phase: Some(RUNNING), parameters, ..CueSounds::NONE };
                audio.update(DT, scene.clone(), fight);
                audio.mix(DT);
                if frame >= 30 {
                    let samples = (DT * OFFLINE_RATE as f32) as usize * 2;
                    power +=
                        audio.block[..samples].iter().map(|&sample| f64::from(sample).powi(2)).sum::<f64>();
                }
            }
            power
        };
        let (quiet, whole) = (power_at(0.0), power_at(1.0));
        let louder_db = 10.0 * (whole / quiet).log10();
        assert!(quiet > 0.0, "the score plays");
        assert!((louder_db - 24.0).abs() < 0.5, "{louder_db:.2} dB louder at an intensity of 1");
    }
}
