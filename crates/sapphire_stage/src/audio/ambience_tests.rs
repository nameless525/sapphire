//! A zone's ambience through the stage (M6 U7): a headless scene walked through hours, wetness and weather as the
//! sandbox's flags set them (`--hour`'s `set_day`, `--weather`, `--weather-state`'s plan, `--wind`), its sound
//! gathered as the apps gather it, into the mixer on a mock backend. And a bed crossing an area's edge and a
//! room's door rendered offline, held to U5's measure of a step.

use std::sync::Arc;

use sapphire_assets::cue::{Attenuation, AttenuationCurve, Bus, CueNode, HitstopResponse};
use sapphire_audio::{
    AmbienceStats, AudioFrame, AudioSystem, CueRng, DeviceState, GUST, HOUR, INDOORS, Listener, MockBackend,
    MockCall, PRECIPITATION, ParameterValue, Room, RoomShape, THUNDER, WETNESS, WIND, WIND_SPEED,
};
use sapphire_render::{Weather, Wind};
use sapphire_world::weather::WeatherPlan;
use sapphire_zone::sounds::{CookedSoundBed, CookedSoundEmitter, CookedSoundScatterer};
use sapphire_zone::{Hours, ZoneShape};

use super::*;
use crate::scene::Scene;

const DT: f32 = 1.0 / 60.0;

const MEADOW: AssetId = AssetId::from_text("a7000000-0000-4000-8000-000000000001");
const NIGHT: AssetId = AssetId::from_text("a7000000-0000-4000-8000-000000000002");
const BROOK: AssetId = AssetId::from_text("a7000000-0000-4000-8000-000000000003");
const CHIRP: AssetId = AssetId::from_text("a7000000-0000-4000-8000-000000000004");

/// Each cue's one sound.
fn sound_of(cue: AssetId) -> AssetId {
    cue.sub_asset("sound")
}

fn cue(id: AssetId, looped: bool, reach: Option<f32>) -> LoadedCue {
    let cue = Cue {
        play: CueNode::one_of(vec![sound_of(id)]),
        volume_db: [0.0, 0.0],
        pitch: [1.0, 1.0],
        attenuation: reach.map(|far| Attenuation { near: 1.0, far, curve: AttenuationCurve::Inverse }),
        bus: Bus::Ambience,
        hitstop: HitstopResponse::Ignore,
        looped,
        ..Cue::default()
    };
    let sound = DecodedSound { sample_rate: 48_000, channels: 1, samples: vec![0.25; 4_800] };
    (id, cue, vec![(sound_of(id), Held::Whole(sound))])
}

fn loaded() -> Loaded {
    Loaded {
        cues: vec![
            cue(MEADOW, true, None),
            cue(NIGHT, true, None),
            cue(BROOK, true, Some(8.0)),
            cue(CHIRP, false, Some(30.0)),
        ],
        score: None,
        voices: Vec::new(),
        lines_unloaded: 0,
        mix: None,
        mouths: HashMap::new(),
        kept: 0,
        ambience: Vec::new(),
    }
}

/// A meadow bed over a box 20 m across with a 5 m edge, a night bed everywhere from 20:00 to 05:00, a brook 20 m
/// east, and birds about the middle by day, about two calls a second.
fn sounds() -> Arc<CookedZoneSounds> {
    Arc::new(CookedZoneSounds {
        emitters: vec![CookedSoundEmitter {
            id: 1,
            name: "brook".to_owned(),
            position: [20.0, 0.5, 0.0],
            cue: BROOK,
            hours: None,
        }],
        beds: vec![
            CookedSoundBed {
                id: 2,
                name: "meadow".to_owned(),
                position: [0.0, 4.0, 0.0],
                shape: ZoneShape::Box { half_extents: [10.0, 4.0, 10.0], yaw: 0.0 },
                edge: 5.0,
                cue: MEADOW,
                hours: None,
            },
            CookedSoundBed {
                id: 3,
                name: "night".to_owned(),
                position: [0.0, 0.0, 0.0],
                shape: ZoneShape::Sphere { radius: 200.0 },
                edge: 0.0,
                cue: NIGHT,
                hours: Some(Hours { from: 20.0, to: 5.0 }),
            },
        ],
        scatterers: vec![CookedSoundScatterer {
            id: 4,
            name: "birds".to_owned(),
            position: [0.0, 3.0, 0.0],
            shape: ZoneShape::Sphere { radius: 6.0 },
            every: 0.5,
            jitter: 0.5,
            seed: 0x5EED,
            cue: CHIRP,
            hours: Some(Hours { from: 6.0, to: 18.0 }),
        }],
    })
}

#[test]
fn both_outputs_gather_the_same_requests_through_an_interruption_and_restart() {
    use sapphire_assets::voice::VoiceLine;
    use sapphire_audio::LineKey;

    let with_line = || Loaded {
        voices: vec![VoiceLines {
            locale: "en".into(),
            lines: vec![VoiceLine { key: "bird".into(), cue: CHIRP }],
        }],
        ..loaded()
    };
    let mut recording = AudioSystem::new(MockBackend::new());
    let mut playback = Playback::load(&mut recording, with_line(), None).unwrap();
    let mut offline = OfflineAudio::with_loaded(with_line(), None).unwrap();
    let option = CueOption { id: CHIRP, repeat: Some(2.5 * DT) };
    playback.repeating = Some(Repeating::new(&option));
    offline.playback.repeating = Some(Repeating::new(&option));
    let mut walk = Walk::new();
    walk.stand(Vec3::ZERO, 1);
    let requests = [CueRequest::new(CHIRP, CueTarget::Flat)];
    for step in 0..5 {
        let tier = if step < 2 { TierId::DesktopHigh } else { TierId::MobileLow };
        let scene = SceneSound {
            tier,
            listener: Listener::default(),
            ambience: Some(Arc::clone(&walk.sounds)),
            ..walk.scene.sound()
        };
        let fight = CueSounds {
            requests: &requests,
            paused: step == 1,
            started_over: step == 3,
            speech: Some(SpeechRequest {
                line: LineKey::of("bird"),
                serial: if step < 3 { 1 } else { 2 },
                target: CueTarget::Flat,
                held: false,
            }),
            ..CueSounds::NONE
        };
        recording.set_interrupted(step == 2);
        offline.system.set_interrupted(step == 2);
        playback.update(&mut recording, DT, scene.clone(), fight);
        offline.update(DT, scene, fight);
        assert_eq!(playback.requests, offline.playback.requests);
        assert_eq!(playback.emitters, offline.playback.emitters);
        assert_eq!(playback.random, offline.playback.random);
        assert_eq!(playback.ambience_random, offline.playback.ambience_random);
        assert_eq!(playback.desk.paused, fight.paused);
        assert_eq!(offline.playback.desk.paused, fight.paused);
        assert_eq!(recording.voice_caps(), voice_caps(tier));
        assert_eq!(offline.system.voice_caps(), voice_caps(tier));
        assert_eq!(recording.stats().cues_played, offline.stats().cues_played);
        assert_eq!(
            recording.speaking().map(|voice| voice.serial),
            offline.speaking().map(|voice| voice.serial)
        );
        if step == 0 || step == 3 {
            assert_eq!(playback.requests[0].target, CueTarget::On(CHARACTER));
            assert!(playback.requests.iter().any(|request| request.cue == MEADOW));
        }
    }
    assert_eq!(offline.speaking().unwrap().serial, 2);
    let mut heard = false;
    offline.mix_with(DT, |samples| heard |= samples.iter().any(|sample| sample.abs() > 0.001));
    assert!(heard);
}

/// The mixer on a mock, and what gathers a frame for it, as `DeviceAudio` holds them.
struct Mixer {
    system: AudioSystem<MockBackend>,
    random: CueRng,
    ambience_random: CueRng,
    emitters: Vec<Emitter>,
    requests: Vec<CueRequest>,
    occlusion: Occlusion,
    ambience: Ambience,
    streams: Vec<AssetId>,
    zone_cues: ZoneCues,
    /// The cues a zone's arrival last asked to load, and where their load lands.
    asked: Vec<AssetId>,
    landing: Option<mpsc::Sender<Result<Loaded, String>>>,
    /// Whether the weather may strike, as `Scene::may_thunder` says.
    strikes: bool,
}

impl Mixer {
    fn new() -> Self {
        Self::with(loaded())
    }

    /// Opened before any zone, as the game's audio is: none of the zone's cues.
    fn empty() -> Self {
        Self::with(Loaded { cues: Vec::new(), ..loaded() })
    }

    fn with(loaded: Loaded) -> Self {
        let mut system = AudioSystem::new(MockBackend::new());
        add_loaded(&mut system, loaded).expect("loads");
        Self {
            system,
            random: CueRng::new(CUE_SEED),
            ambience_random: CueRng::new(AMBIENCE_SEED),
            emitters: Vec::with_capacity(occlusion::MAX_MEASURED),
            requests: Vec::with_capacity(REQUESTS),
            occlusion: Occlusion::new(),
            ambience: Ambience::new(),
            streams: Vec::new(),
            zone_cues: ZoneCues::holding(Vec::new()),
            asked: Vec::new(),
            landing: None,
            strikes: false,
        }
    }

    /// Follows the zone on stage as `DeviceAudio::follow_zone` does, its load held until [`Self::land`].
    fn follow(&mut self, sounds: Option<&Arc<CookedZoneSounds>>) {
        self.follow_coming(sounds, &[]);
    }

    /// [`Self::follow`], with the sounds of the zones `coming` (M6 line 51, `Scene::coming_sounds`).
    fn follow_coming(&mut self, sounds: Option<&Arc<CookedZoneSounds>>, coming: &[Arc<CookedZoneSounds>]) {
        let (asked, landing) = (&mut self.asked, &mut self.landing);
        let zone_cues = &mut self.zone_cues;
        follow_zone(
            &mut self.system,
            &mut self.streams,
            zone_cues,
            sounds,
            coming.iter(),
            self.strikes,
            |missing| {
                let (sender, receiver) = mpsc::channel();
                *asked = missing.ambience;
                *landing = Some(sender);
                Ok(receiver)
            },
        )
        .expect("follows");
    }

    /// The asked cues' load lands, decoded, as the warm-up pool sends it.
    fn land(&mut self) {
        let cues = (self.asked.iter())
            .map(|&id| match id {
                MEADOW => {
                    let (_, cue, _) = cue(id, true, None);
                    let sound = Sound {
                        channels: 1,
                        sample_rate: 48_000,
                        frames: 48_000,
                        vorbis: Vec::new(),
                        mouth: None,
                    };
                    (id, cue, vec![(sound_of(id), Held::Streamed(Arc::new(sound)))])
                }
                CHIRP => cue(id, false, Some(30.0)),
                BROOK => cue(id, true, Some(8.0)),
                _ => cue(id, true, None),
            })
            .collect();

        let sender = self.landing.take().expect("a load in flight");
        sender.send(Ok(Loaded { cues, ..loaded() })).expect("sent");
    }

    /// One frame of `scene`'s sound: the parameters it set.
    fn update(&mut self, scene: &SceneSound) -> FrameParameters {
        self.update_with(scene, &CueSounds::NONE)
    }

    /// One frame of `scene`'s sound beside `fight`'s, as `DeviceAudio::update` gathers them.
    fn update_with(&mut self, scene: &SceneSound, fight: &CueSounds<'_>) -> FrameParameters {
        if fight.started_over {
            self.system.stop_voices();
        }
        let mut heard = Gathered {
            emitters: &mut self.emitters,
            requests: &mut self.requests,
            occlusion: &mut self.occlusion,
            ambience: &mut self.ambience,
            ambience_streams: &self.streams,
            thunders: &mut 0,
        };
        let (parameters, starts) = heard.gather(&self.system, DT, scene, fight, &[]);
        let frame = AudioFrame {
            emitters: &self.emitters,
            cues: &self.requests[..starts],
            ambience: &self.requests[starts..],
            rooms: scene.rooms(),
            parameters,
            ..AudioFrame::new(DT, scene.listener)
        };
        self.system.update_apart(&frame, &mut self.random, &mut self.ambience_random);
        parameters
    }
}

/// What a stretch of frames did: the sounds started, in order, and how many voices it stopped.
#[derive(Debug, Default, PartialEq)]
struct Did {
    started: Vec<AssetId>,
    stopped: usize,
}

fn did(calls: Vec<MockCall>) -> Did {
    let mut did = Did::default();
    for call in calls {
        match call {
            MockCall::StartVoice { sound, .. } => did.started.push(sound),
            MockCall::StopVoice { .. } => did.stopped += 1,
            _ => {}
        }
    }
    did
}

fn number(parameters: &FrameParameters, name: Name) -> f32 {
    match parameters.get(name) {
        Some(ParameterValue::Number(value)) => value,
        other => panic!("{name:?}: {other:?}"),
    }
}

/// A frame's numbers, as the walk records them.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Heard {
    hour: f32,
    wetness: f32,
    precipitation: f32,
    wind: f32,
    wind_speed: f32,
    gust: f32,
    thunder: f32,
    indoors: f32,
}

fn heard(parameters: &FrameParameters) -> Heard {
    Heard {
        hour: number(parameters, HOUR),
        wetness: number(parameters, WETNESS),
        precipitation: number(parameters, PRECIPITATION),
        wind: number(parameters, WIND),
        wind_speed: number(parameters, WIND_SPEED),
        gust: number(parameters, GUST),
        thunder: number(parameters, THUNDER),
        indoors: number(parameters, INDOORS),
    }
}

/// One leg of a walk: frames at a place, under what the flags set before it.
struct Leg {
    did: Did,
    last: Heard,
    stats: AmbienceStats,
}

struct Walk {
    scene: Scene,
    mixer: Mixer,
    sounds: Arc<CookedZoneSounds>,
    /// Whether the next frame's fight starts over, every voice stopped.
    start_over: bool,
    /// Whether the zone on stage has no sounds, as after a trip to one without.
    soundless: bool,
}

impl Walk {
    fn new() -> Self {
        let mut scene = Scene::new([[-0.5, 0.0, -0.5], [0.5, 2.0, 0.5]], false);
        // `--hour 12`, the day standing still.
        scene.set_day(12.0, None);
        // `--wind 0`: calm.
        scene.set_wind(Wind { strength: 0.0, ..Wind::default() });
        Self { scene, mixer: Mixer::new(), sounds: sounds(), start_over: false, soundless: false }
    }

    /// `frames` frames standing at `at`, the scene stepped and drawn as the app does, its sound with the zone's
    /// ambience, as a zone on stage gives it.
    fn stand(&mut self, at: Vec3, frames: usize) -> Leg {
        self.mixer.system.backend_mut().take_calls();
        let mut last = None;
        for _ in 0..frames {
            self.scene.step();
            let _packet = self.scene.frame_packet(1.0, None, &mut ());
            self.scene.end_frame();
            let sounds = (!self.soundless).then(|| Arc::clone(&self.sounds));
            let sound = SceneSound {
                ambience: sounds.clone(),
                listener: Listener { position: at, ..Listener::default() },
                ..self.scene.sound()
            };
            self.mixer.follow(sounds.as_ref());
            let fight = CueSounds { started_over: std::mem::take(&mut self.start_over), ..CueSounds::NONE };
            last = Some(heard(&self.mixer.update_with(&sound, &fight)));
        }
        let calls = self.mixer.system.backend_mut().take_calls();
        Leg { did: did(calls), last: last.expect("a frame"), stats: self.mixer.ambience.stats() }
    }
}

/// The walk, start to end: what each leg started and stopped, its last frame's parameters and its counters.
fn walk() -> Vec<(Did, Heard, AmbienceStats)> {
    let mut walk = Walk::new();
    let mut legs = Vec::new();
    let mut record = |leg: Leg| legs.push((leg.did, leg.last, leg.stats));
    // Noon in the meadow's middle, dry and calm: the meadow, and the birds, about two calls a second.
    let noon = walk.stand(Vec3::ZERO, 120);
    assert_eq!(
        noon.did.started.iter().filter(|&&sound| sound == sound_of(MEADOW)).count(),
        1,
        "{:?}",
        noon.did
    );
    let calls = noon.did.started.iter().filter(|&&sound| sound == sound_of(CHIRP)).count();
    assert!((2..=6).contains(&calls), "about four calls in two seconds: {calls}");
    assert!(!noon.did.started.contains(&sound_of(NIGHT)) && !noon.did.started.contains(&sound_of(BROOK)));
    assert_eq!((noon.stats.beds, noon.stats.emitters), (1, 0));
    assert!((noon.last.hour - 12.0).abs() < 1e-3, "{:?}", noon.last);
    assert_eq!((noon.last.wetness, noon.last.precipitation, noon.last.gust), (0.0, 0.0, 0.0), "dry and calm");
    record(noon);
    // East, 3 m past the meadow's box: its share falls, and the brook 7 m off comes in.
    let edge = walk.stand(Vec3::new(13.0, 0.0, 0.0), 30);
    let looped: Vec<AssetId> =
        (edge.did.started.iter()).filter(|&&sound| sound != sound_of(CHIRP)).copied().collect();
    assert_eq!(looped, [sound_of(BROOK)], "the brook alone starts: the meadow plays on");
    assert_eq!((edge.stats.beds, edge.stats.emitters), (1, 1));
    record(edge);
    // 7 m past it: past its 5 m edge and the 2 m it stays, the meadow fades out over a second and stops.
    let out = walk.stand(Vec3::new(17.0, 0.0, 0.0), 90);
    assert!(out.did.started.iter().all(|&sound| sound == sound_of(CHIRP)), "{:?}", out.did);
    assert_eq!(out.did.stopped, 1, "the meadow's voice");
    assert_eq!((out.stats.beds, out.stats.emitters), (0, 1));
    record(out);
    // Back in the middle at 22:00 (`--hour 22`): the night's bed comes in, the meadow again, no birds.
    walk.scene.set_day(22.0, None);
    let night = walk.stand(Vec3::ZERO, 120);
    let mut started = night.did.started.clone();
    started.sort_unstable();
    let mut expected = vec![sound_of(MEADOW), sound_of(NIGHT)];
    expected.sort_unstable();
    assert_eq!(started, expected, "both beds, and not a call");
    assert_eq!(night.did.stopped, 1, "the brook, left behind");
    assert!((night.last.hour - 22.0).abs() < 1e-3);
    record(night);
    // `--weather wet` and a storm's plan (`--weather-state storm`): wet ground, rain, wind and thunder.
    let document = sapphire_world::weather::default_weather();
    let storm = document.state("storm").expect("shipped");
    walk.scene.set_weather_plan(Arc::clone(&document), Some(WeatherPlan::always(storm)));
    walk.scene.set_weather(Some(Weather { wetness: 0.8, ..Weather::DRY }));
    let stormy = walk.stand(Vec3::ZERO, 30);
    assert_eq!(stormy.last.wetness, 0.8, "the flag's wetness");
    assert!(stormy.last.precipitation > 0.5 && stormy.last.thunder > 0.5, "{:?}", stormy.last);
    assert!(stormy.last.wind > 0.4, "the state's keyed wind: {:?}", stormy.last);
    assert!(
        stormy.last.gust <= stormy.last.wind_speed.clamp(0.0, 1.0),
        "a gust is the air's: {:?}",
        stormy.last
    );
    assert_eq!(
        stormy.did,
        Did::default(),
        "the same beds play on: what they do with the weather is their cues'"
    );
    assert_eq!(stormy.last.indoors, 0.0);
    record(stormy);
    // A fight starts over, every voice stopped: the beds the listener stands in start again (the review's first).
    walk.start_over = true;
    let again = walk.stand(Vec3::ZERO, 30);
    let mut started = again.did.started.clone();
    started.sort_unstable();
    assert_eq!(started, expected, "both beds again: {:?}", again.did);
    assert_eq!((again.stats.beds, again.stats.emitters), (2, 0));
    record(again);
    // A trip to another zone whose first bed is the meadow's cue again: the old zone's loops end and the new
    // one's starts, on an ID of its own (the review's second).
    walk.sounds =
        Arc::new(CookedZoneSounds { beds: vec![sounds().beds[0].clone()], ..CookedZoneSounds::default() });
    let trip = walk.stand(Vec3::ZERO, 90);
    assert_eq!(trip.did.started, [sound_of(MEADOW)], "{:?}", trip.did);
    assert_eq!(trip.did.stopped, 2, "the last zone's meadow and night, faded out");
    assert_eq!((trip.stats.beds, trip.stats.emitters), (1, 0));
    record(trip);
    legs
}

/// The walk's beds, emitters and calls by the hour, the wetness and the weather; the same walk twice is the same
/// to the call.
#[test]
fn a_zone_walk_plays_its_ambience_by_the_hour_the_wetness_and_the_weather() {
    let first = walk();
    let again = walk();
    assert_eq!(first.len(), again.len());
    for (leg, (a, b)) in first.iter().zip(&again).enumerate() {
        assert_eq!(a.0, b.0, "leg {leg}'s calls");
        assert_eq!(a.1, b.1, "leg {leg}'s parameters");
        assert_eq!(a.2, b.2, "leg {leg}'s counters");
    }
}

/// As Y3's review found: the gust is weighted by the air's speed up to a breeze, so a gust front in calm air sets
/// nothing, and the indoors parameter moves over the room's fade, never stepping.
#[test]
fn a_gust_in_calm_air_is_none_and_indoors_moves_over_the_fade() {
    let room = |outdoor| Room {
        position: Vec3::ZERO,
        shape: RoomShape::Box { half_extents: Vec3::splat(4.0) },
        priority: 1,
        reverb: Name::new("shelter"),
        outdoor,
        fade: 0.5,
    };
    let rooms = [room(false)];
    let mut mixer = Mixer::new();
    let sounds = sounds();
    let scene = |weather, at, rooms: &[Room]| SceneSound {
        listener: Listener { position: at, ..Listener::default() },
        world_time_scale: 1.0,
        character: Vec3::ZERO,
        hitstop: false,
        tier: TierId::DesktopHigh,
        rooms: Some(Arc::from(rooms)),
        rooms_origin: Vec3::ZERO,
        weather,
        ambience: Some(Arc::clone(&sounds)),
        hour: 12.0,
        wetness: 0.0,
        seconds: 0.0,
        thunders: Default::default(),
    };
    let calm = WeatherAudio { gust: 0.6, wind_speed: 0.0, ..WeatherAudio::default() };
    assert_eq!(number(&mixer.update(&scene(calm, Vec3::splat(9.0), &rooms)), GUST), 0.0);
    let half = WeatherAudio { gust: 0.6, wind_speed: 0.5, ..WeatherAudio::default() };
    assert!((number(&mixer.update(&scene(half, Vec3::splat(9.0), &rooms)), GUST) - 0.3).abs() < 1e-6);
    let gale = WeatherAudio { gust: 0.6, wind_speed: 3.0, ..WeatherAudio::default() };
    assert!((number(&mixer.update(&scene(gale, Vec3::splat(9.0), &rooms)), GUST) - 0.6).abs() < 1e-6);
    // In at the door: a frame's step at most, 0.5 s to cross.
    let mut indoors = Vec::new();
    for _ in 0..40 {
        indoors.push(number(&mixer.update(&scene(calm, Vec3::ZERO, &rooms)), INDOORS));
    }
    let most = indoors.windows(2).map(|pair| pair[1] - pair[0]).fold(indoors[0], f32::max);
    assert!(most <= DT / 0.5 + 1e-6, "{most}");
    assert_eq!(*indoors.last().expect("frames"), 1.0, "in, after the fade");
    // An outdoor room is out.
    let open = [room(true)];
    for _ in 0..40 {
        mixer.update(&scene(calm, Vec3::ZERO, &open));
    }
    assert_eq!(number(&mixer.update(&scene(calm, Vec3::ZERO, &open)), INDOORS), 0.0);
}

/// No allocation on the frame thread past each start's own: frames that start nothing allocate nothing.
#[test]
fn a_frame_of_ambience_that_starts_nothing_allocates_nothing() {
    let mut walk = Walk::new();
    let at = Vec3::new(13.0, 0.0, 0.0);
    // Warm: the meadow, the brook and the birds' first calls at noon, then the night's bed at 03:00, faded in.
    walk.stand(at, 120);
    walk.scene.set_day(3.0, None);
    walk.stand(at, 90);
    // The same frame again and again, at 03:00 with the clock held: nothing new to start.
    let sound = SceneSound {
        ambience: Some(Arc::clone(&walk.sounds)),
        listener: Listener { position: at, ..Listener::default() },
        ..walk.scene.sound()
    };
    walk.mixer.update(&sound);
    let ((), counts) = sapphire_core::alloc::count_in_scope(|| {
        for _ in 0..60 {
            walk.mixer.follow(Some(&walk.sounds));
            walk.mixer.update(&sound);
        }
    });
    if sapphire_core::alloc::PER_THREAD_COUNTS {
        assert_eq!(counts.allocations, 0, "a frame of the same ambience");
    }
    // A load in flight that hasn't landed: following waits for it, and allocates nothing.
    let (_sender, waiting) = mpsc::channel();
    walk.mixer.zone_cues.decoding = Some(waiting);
    let ((), counts) = sapphire_core::alloc::count_in_scope(|| {
        for _ in 0..60 {
            walk.mixer.follow(Some(&walk.sounds));
            walk.mixer.update(&sound);
        }
    });
    if sapphire_core::alloc::PER_THREAD_COUNTS {
        assert_eq!(counts.allocations, 0, "a frame waiting on a zone's cues");
    }
    assert_eq!(walk.mixer.ambience.stats().beds, 2, "the meadow and the night's bed play on");
}

/// A rising sweep, 200 Hz to 2 kHz over half a second, a quarter of full scale: it loops with no seam of its own.
fn sweep() -> DecodedSound {
    const RATE: u32 = 48_000;
    let seconds = 0.5;
    let samples = (0..(seconds * RATE as f32) as usize)
        .map(|frame| {
            let time = frame as f32 / RATE as f32;
            let phase = 200.0 * time + 1_800.0 * time * time / (2.0 * seconds);
            0.25 * (std::f32::consts::TAU * phase).sin()
        })
        .collect();
    DecodedSound { sample_rate: RATE, channels: 1, samples }
}

fn largest_step(samples: &[f32]) -> f32 {
    samples.windows(2).map(|pair| (pair[1] - pair[0]).abs()).fold(0.0, f32::max)
}

/// The meadow's bed through the real mixer with no device, the listener at `at(frame)` for `frames` frames, a
/// shelter's door 6 m north: the left channel.
fn render(frames: usize, at: impl Fn(usize) -> Vec3) -> Vec<f32> {
    use sapphire_assets::cue::{CueCurve, CurvePoint, CurveTarget};
    let point = |at, value| CurvePoint { at, value };
    let indoors = |target, points| CueCurve { on: "indoors".to_owned(), target, points, default: 0.0 };
    let (_, mut bed, _) = cue(MEADOW, true, None);
    bed.volume_db = [-6.0, -6.0];
    bed.curves = vec![
        indoors(CurveTarget::Volume, vec![point(0.0, 0.0), point(1.0, -12.0)]),
        indoors(CurveTarget::LowPass, vec![point(0.0, 20_000.0), point(1.0, 1_200.0)]),
    ];
    let loaded =
        Loaded { cues: vec![(MEADOW, bed, vec![(sound_of(MEADOW), Held::Whole(sweep()))])], ..loaded() };
    let mut audio = OfflineAudio::with_loaded(loaded, None).expect("an offline mixer");
    let sounds =
        Arc::new(CookedZoneSounds { beds: vec![sounds().beds[0].clone()], ..CookedZoneSounds::default() });
    let shelter: Arc<[Room]> = Arc::from([Room {
        position: Vec3::new(0.0, 1.0, -9.0),
        shape: RoomShape::Box { half_extents: Vec3::new(2.0, 2.0, 3.0) },
        priority: 1,
        reverb: Name::new("shelter"),
        outdoor: false,
        fade: 0.4,
    }]);
    let mut out = Vec::new();
    for frame in 0..frames {
        let scene = SceneSound {
            listener: Listener { position: at(frame), ..Listener::default() },
            world_time_scale: 1.0,
            character: at(frame),
            hitstop: false,
            tier: TierId::DesktopHigh,
            rooms: Some(Arc::clone(&shelter)),
            rooms_origin: Vec3::ZERO,
            weather: WeatherAudio::default(),
            ambience: Some(Arc::clone(&sounds)),
            thunders: Default::default(),
            hour: 12.0,
            wetness: 0.0,
            seconds: frame as f64 * f64::from(DT),
        };
        audio.update(DT, scene, CueSounds::NONE);
        audio.mix(DT);
        let samples = (DT * OFFLINE_RATE as f32) as usize * 2;
        out.extend(audio.block[..samples].chunks(2).map(|frame| frame[0]));
    }
    out
}

/// U5's measure: a bed whose share falls across its area's edge, and whose `indoors` curves close it through a
/// room's door, steps no further sample to sample than the bed standing.
#[test]
fn a_bed_crossing_its_edge_and_a_door_steps_no_further_than_standing() {
    const FRAMES: usize = 400;
    let lerp = |from: Vec3, to: Vec3, frame: usize, start: usize, length: usize| {
        from.lerp(to, (frame.saturating_sub(start) as f32 / length as f32).min(1.0))
    };
    let (yard, inside, east) = (Vec3::ZERO, Vec3::new(0.0, 0.0, -9.0), Vec3::new(16.0, 0.0, 0.0));
    let walked = render(FRAMES, |frame| match frame {
        0..60 => yard,
        // In through the door at z = -6 and out again, a second each way.
        60..150 => lerp(yard, inside, frame, 60, 60),
        150..210 => lerp(inside, yard, frame, 150, 60),
        // East, out of the box at 10 m and past its 5 m edge at 15 m, in a second and a half.
        _ => lerp(yard, east, frame, 210, 90),
    });
    let standing = render(FRAMES, |_| yard);
    let frame = |at: usize| at * (DT * OFFLINE_RATE as f32) as usize;
    let still = largest_step(&standing[frame(10)..]);
    let moving = largest_step(&walked[frame(10)..]);
    #[allow(clippy::print_stdout, reason = "the measurement the plan's note reports")]
    {
        println!("largest step: walking through the door and over the edge {moving:.4}, standing {still:.4}");
    }
    assert!(still > 0.01, "the bed plays: {still}");
    assert!(moving <= still * 1.01, "walking stepped {moving}, standing {still}");
    // Past the edge, it's gone.
    let gone = walked[frame(FRAMES - 10)..].iter().fold(0.0_f32, |most, sample| most.max(sample.abs()));
    assert!(gone < 1e-4, "past the edge: {gone}");
}

/// The review's third: a cue the mixer wasn't given takes no place among the heard, however close.
#[test]
fn a_sound_whose_cue_isnt_loaded_takes_no_place() {
    const UNKNOWN: AssetId = AssetId::from_text("a7000000-0000-4000-8000-0000000000ff");
    let mut walk = Walk::new();
    let mut zone = (*sounds()).clone();
    zone.emitters.push(CookedSoundEmitter {
        id: 9,
        name: "unloaded".to_owned(),
        position: [14.0, 0.5, 0.0],
        cue: UNKNOWN,
        hours: None,
    });
    walk.sounds = Arc::new(zone);
    let leg = walk.stand(Vec3::new(13.0, 0.0, 0.0), 10);
    assert_eq!((leg.stats.beds, leg.stats.emitters), (1, 1), "the meadow and the brook alone");
    assert_eq!(walk.mixer.system.stats().dropped_unknown, 0, "nothing asked of a cue it doesn't have");
}

/// The review's fourth: a bed handed over stays, silent, until the listener is 2 m past its edge, so one standing
/// about the edge doesn't start it again and again.
#[test]
fn a_bed_stays_a_little_past_its_edge() {
    let mut walk = Walk::new();
    walk.stand(Vec3::ZERO, 10);
    // 5.5 m past the box, half a metre past the edge: held, at nothing.
    let past = walk.stand(Vec3::new(15.5, 0.0, 0.0), 90);
    // (The brook, 4.5 m off, comes in, and the birds call.)
    assert!(!past.did.started.contains(&sound_of(MEADOW)) && past.did.stopped == 0, "{:?}", past.did);
    assert_eq!(past.stats.beds, 1);
    assert_eq!(walk.mixer.ambience.levels().last(), Some(&0.0), "the meadow, silent there");
    // Back and forth across the edge: never started again.
    for frame in 0..60 {
        let x = if frame % 2 == 0 { 14.9 } else { 15.1 };
        let leg = walk.stand(Vec3::new(x, 0.0, 0.0), 1);
        assert!(leg.did.started.iter().all(|&sound| sound != sound_of(MEADOW)), "{frame}: {:?}", leg.did);
    }
    // A listener who never was in hears nothing there.
    let mut fresh = Walk::new();
    assert_eq!(fresh.stand(Vec3::new(15.5, 0.0, 0.0), 10).stats.beds, 0);
}

/// The review's sixth: the frame's parameters are set in a zone with no sounds, as in one with them.
#[test]
fn the_frames_parameters_are_set_without_sounds() {
    let mut walk = Walk::new();
    walk.scene.set_day(7.0, None);
    walk.stand(Vec3::ZERO, 1);
    let sound = SceneSound { ambience: None, ..walk.scene.sound() };
    let parameters = walk.mixer.update(&sound);
    assert!((number(&parameters, HOUR) - 7.0).abs() < 1e-3);
    assert_eq!(number(&parameters, INDOORS), 0.0);
    assert_eq!(walk.mixer.ambience.stats().beds, 0);
}

#[test]
fn a_loop_waits_for_a_shared_emitter_slot_and_gets_it_back() {
    let mut walk = Walk::new();
    walk.stand(Vec3::ZERO, 1);
    let emitters = (1..=6)
        .map(|id| CookedSoundEmitter {
            id,
            name: format!("brook{id}"),
            position: [0.1 * id as f32, 0.0, 0.0],
            cue: BROOK,
            hours: None,
        })
        .collect();
    let scene = SceneSound {
        ambience: Some(Arc::new(CookedZoneSounds { emitters, ..Default::default() })),
        listener: Listener::default(),
        ..walk.scene.sound()
    };
    let fighters: Vec<_> = (1..=58).map(|n| Emitter::new(EmitterId(n), Vec3::ZERO, false)).collect();
    let mut mixer = Mixer::new();
    for (actors, starts) in [(58, 5), (57, 1), (58, 0), (58, 0), (57, 1)] {
        mixer.update_with(&scene, &CueSounds { emitters: &fighters[..actors], ..CueSounds::NONE });
        assert_eq!(mixer.emitters.len(), sapphire_audio::MAX_EMITTERS);
        assert_eq!(mixer.requests.len(), starts);
        assert_eq!(did(mixer.system.backend_mut().take_calls()).started.len(), starts);
    }
}

/// While the simulation waits its loops do, and the zone's go on.
#[test]
fn a_held_fight_holds_its_own_emitters_and_no_one_elses() {
    let mut walk = Walk::new();
    walk.stand(Vec3::ZERO, 1);
    let scene = SceneSound { ambience: Some(Arc::clone(&walk.sounds)), ..walk.scene.sound() };
    let mut mixer = Mixer::new();
    let fighters = [Emitter::new(EmitterId(1), Vec3::ZERO, false)];
    for held in [false, true, false] {
        mixer.update_with(&scene, &CueSounds { emitters: &fighters, held, ..CueSounds::NONE });
        assert!(mixer.emitters.len() > 2, "the zone's too");
        for emitter in &mixer.emitters {
            assert_eq!(emitter.held, held && emitter.id == EmitterId(1), "{emitter:?}");
        }
    }
}

/// A tone of a quarter of full scale at 200 Hz, half a second, which loops with no seam.
fn tone() -> DecodedSound {
    const RATE: u32 = 48_000;
    let samples = (0..RATE as usize / 2)
        .map(|frame| 0.25 * (std::f32::consts::TAU * 200.0 * frame as f32 / RATE as f32).cos())
        .collect();
    DecodedSound { sample_rate: RATE, channels: 1, samples }
}

#[test]
fn a_long_offline_mix_reaches_the_same_silence_as_four_quarters() {
    let mut walk = Walk::new();
    walk.stand(Vec3::ZERO, 1);
    for dt in [1.0, 0.25] {
        let mut clip = tone();
        clip.samples.extend_from_within(..12_000);
        let (_, cue, _) = cue(MEADOW, false, None);
        let payload = Loaded {
            cues: vec![(MEADOW, cue, vec![(sound_of(MEADOW), Held::Whole(clip))])],
            ..Loaded::default()
        };
        let mut audio = OfflineAudio::with_loaded(payload, None).unwrap();
        let requests = [CueRequest::new(MEADOW, CueTarget::On(CHARACTER))];
        let scene = SceneSound { ambience: None, ..walk.scene.sound() };
        audio.update(DT, scene, CueSounds { requests: &requests, ..CueSounds::NONE });
        let mut samples = Vec::new();
        for _ in 0..(1.0 / dt) as usize {
            audio.mix_with(dt, |block| samples.extend_from_slice(block));
        }
        assert_eq!(samples.len(), 2 * OFFLINE_RATE as usize);
        assert!(samples[OFFLINE_RATE as usize..].iter().any(|v| v.abs() > 0.01));
        audio.mix_with(0.05, |block| assert!(block.iter().all(|v| v.abs() < 0.0001)));
    }
}

/// The review's fifth: a bed with a hard edge whose hours open and shut while the listener stands in it comes in
/// and goes out over [`AMBIENCE_FADE`], measured on a steady tone's envelope: never more than a twentieth of its
/// level between two 10 ms blocks, where a start at its level or a 5 ms cut moves all of it.
#[test]
fn a_bed_whose_hours_open_and_shut_fades_in_and_out() {
    const FRAMES: usize = 330;
    let (_, mut bed, _) = cue(NIGHT, true, None);
    bed.volume_db = [0.0, 0.0];
    let loaded =
        Loaded { cues: vec![(NIGHT, bed, vec![(sound_of(NIGHT), Held::Whole(tone()))])], ..loaded() };
    let mut audio = OfflineAudio::with_loaded(loaded, None).expect("an offline mixer");
    let night = sounds().beds[1].clone();
    assert_eq!(night.edge, 0.0, "a hard edge");
    let sounds = Arc::new(CookedZoneSounds { beds: vec![night], ..CookedZoneSounds::default() });
    let mut out = Vec::new();
    for frame in 0..FRAMES {
        // Shut, open from frame 60 to 180, shut again.
        let hour = if (60..180).contains(&frame) { 21.0 } else { 19.5 };
        let scene = SceneSound {
            listener: Listener::default(),
            world_time_scale: 1.0,
            character: Vec3::ZERO,
            hitstop: false,
            tier: TierId::DesktopHigh,
            rooms: None,
            rooms_origin: Vec3::ZERO,
            weather: WeatherAudio::default(),
            ambience: Some(Arc::clone(&sounds)),
            thunders: Default::default(),
            hour,
            wetness: 0.0,
            seconds: frame as f64 * f64::from(DT),
        };
        audio.update(DT, scene, CueSounds::NONE);
        audio.mix(DT);
        let samples = (DT * OFFLINE_RATE as f32) as usize * 2;
        out.extend(audio.block[..samples].chunks(2).map(|frame| frame[0]));
    }
    let block = OFFLINE_RATE as usize / 100;
    let peaks: Vec<f32> = out
        .chunks(block)
        .map(|chunk| chunk.iter().fold(0.0_f32, |most, sample| most.max(sample.abs())))
        .collect();
    let full = peaks.iter().copied().fold(0.0, f32::max);
    assert!(full > 0.05, "the bed plays: {full}");
    let most = peaks.windows(2).map(|pair| (pair[1] - pair[0]).abs()).fold(0.0, f32::max);
    #[allow(clippy::print_stdout, reason = "the measurement the plan's note reports")]
    {
        println!("largest envelope step between 10 ms blocks: {most:.4} of a level of {full:.4}");
    }
    assert!(most <= full / 20.0, "the envelope stepped {most} of {full}");
    // A second after it shut, it's gone.
    let gone = peaks[peaks.len() - 10..].iter().copied().fold(0.0, f32::max);
    assert!(gone < 1e-4, "after the fade: {gone}");
}

/// Round 3 of the review: audio opened before any zone is on stage, as the game's is, then a zone arriving whose
/// cues the mixer wasn't given: nothing is handed over until its load lands, then its bed starts, faded in; a
/// trip to another zone with a cue of its own does the same.
#[test]
fn a_zone_arriving_after_audio_opened_loads_its_cues_and_plays_them() {
    const RAIN: AssetId = AssetId::from_text("a7000000-0000-4000-8000-000000000005");
    let mut walk = Walk { mixer: Mixer::empty(), ..Walk::new() };
    walk.mixer.follow(None);
    assert!(walk.mixer.landing.is_none(), "no zone, nothing to load");
    // The zone arrives: its four cues are asked for, and until they land nothing is handed over or called.
    let waiting = walk.stand(Vec3::ZERO, 30);
    let mut all = vec![MEADOW, NIGHT, BROOK, CHIRP];
    all.sort_unstable();
    assert_eq!(walk.mixer.asked, all);
    assert_eq!(waiting.did, Did::default());
    assert_eq!((waiting.stats.beds, waiting.stats.emitters), (0, 0));
    walk.mixer.land();
    let landed = walk.stand(Vec3::ZERO, 90);
    assert_eq!(
        landed.did.started.iter().filter(|&&sound| sound == sound_of(MEADOW)).count(),
        1,
        "{:?}",
        landed.did
    );
    assert!(landed.did.started.contains(&sound_of(CHIRP)), "the birds too, once their cue is in");
    assert_eq!(landed.stats.beds, 1);
    assert_eq!(walk.mixer.streams, [MEADOW], "the landing's streamed cues joined the mixer's");
    assert_eq!(landed.stats.streamed, 1, "the meadow, streamed");
    // A trip to a zone whose bed is a cue the mixer hasn't: only that one is asked for.
    let mut rain = sounds().beds[0].clone();
    rain.cue = RAIN;
    walk.sounds = Arc::new(CookedZoneSounds { beds: vec![rain], ..CookedZoneSounds::default() });
    let tripped = walk.stand(Vec3::ZERO, 90);
    assert_eq!(walk.mixer.asked, [RAIN]);
    assert!(!tripped.did.started.contains(&sound_of(RAIN)));
    assert_eq!(tripped.did.stopped, 1, "the last zone's meadow, faded out");
    walk.mixer.land();
    let raining = walk.stand(Vec3::ZERO, 30);
    assert_eq!(raining.did.started, [sound_of(RAIN)]);
    assert_eq!(raining.stats.beds, 1);
    // The last zone's cues have left the mixer once no voice plays them (M6 line 51): its meadow faded out, its
    // streamed meadow with them; a chirp the mock never ends keeps its own.
    for cue in [MEADOW, NIGHT, BROOK] {
        assert!(!walk.mixer.system.holds_cue(cue), "{cue} left");
    }
    let chirping = walk.mixer.system.cue_voices(CHIRP).0 > 0;
    assert_eq!(walk.mixer.system.holds_cue(CHIRP), chirping, "the birds' cue, while a chirp plays");
    assert_eq!(walk.mixer.streams, [] as [AssetId; 0]);
}

/// Round 4 of the review: a trip to a zone without sounds fades what was handed over over [`AMBIENCE_FADE`], as a
/// sound left out does, rather than cutting it: nothing stops until the meadow is silent.
#[test]
fn a_trip_to_a_zone_without_sounds_fades_the_meadow() {
    let mut walk = Walk::new();
    walk.stand(Vec3::ZERO, 120);
    walk.soundless = true;
    let fading = walk.stand(Vec3::ZERO, 30);
    assert_eq!(fading.did.stopped, 0, "half a fade in, still playing");
    assert_eq!(fading.stats.beds, 1);
    let level = walk.mixer.ambience.levels()[0];
    assert!((0.4..0.6).contains(&level), "half faded: {level}");
    let faded = walk.stand(Vec3::ZERO, 45);
    assert_eq!(faded.did.stopped, 1, "the meadow, once silent: {:?}", faded.did);
    assert_eq!((faded.stats.beds, faded.stats.emitters, faded.stats.streamed), (0, 0, 0));
    assert!(walk.mixer.ambience.levels().is_empty());
}

/// Round 4 of the review: with no output, a loop the mixer can't start is asked for once a fade at most.
#[test]
fn with_no_output_a_loop_is_asked_for_once_a_second() {
    let mut walk = Walk::new();
    // 03:00: the night's bed and the meadow, no birds.
    walk.scene.set_day(3.0, None);
    walk.mixer.system.backend_mut().set_state(DeviceState::NoDevice);
    walk.stand(Vec3::ZERO, 120);
    let dropped = walk.mixer.system.stats().dropped_no_output;
    // Two beds, each asked at 0 s, 1 s and perhaps 2 s.
    assert!((4..=6).contains(&dropped), "{dropped}");
}

/// Round 4 of the review: a loop the caps refuse is asked for once a fade at most, and its picks come from the
/// ambience's stream, never the fight's.
#[test]
fn a_loop_the_caps_refuse_is_asked_for_once_a_second_and_moves_no_fight_pick() {
    let mut walk = Walk::new();
    walk.scene.set_day(3.0, None);
    walk.mixer.system.set_voice_caps(VoiceCaps { real: 1, virtual_voices: 0 });
    walk.stand(Vec3::new(13.0, 0.0, 0.0), 120);
    let refused = walk.mixer.system.stats().dropped_voice_limit;
    assert!((1..=6).contains(&refused), "{refused}");
    assert_eq!(walk.mixer.random, CueRng::new(CUE_SEED), "the fight's picks are where they began");
}

/// Rounds 4 and 5 of the review: a load that fails is asked for again after [`ZONE_CUES_RETRY`] frames, not every
/// frame, each wait twice the last up to [`ZONE_CUES_MOST_WAIT`], and from [`ZONE_CUES_RETRY`] again when another
/// zone arrives; a landing that left a cue out asks for that one again after the wait.
#[test]
fn a_zone_load_that_fails_is_asked_again_after_a_wait() {
    let mut mixer = Mixer::empty();
    let sounds = sounds();
    let mut asked = Vec::new();
    let follow = |mixer: &mut Mixer, sounds: &Arc<CookedZoneSounds>, frame: u32, asked: &mut Vec<u32>| {
        let (zone_cues, none) = (&mut mixer.zone_cues, std::iter::empty());
        follow_zone(&mut mixer.system, &mut mixer.streams, zone_cues, Some(sounds), none, false, |_| {
            asked.push(frame);
            Err(AppInitError::msg("unreadable"))
        })
        .expect("follows");
    };
    for frame in 0..6_000 {
        follow(&mut mixer, &sounds, frame, &mut asked);
    }
    assert_eq!(asked, [0, 300, 900, 2_100, 3_900, 5_700], "5, 10, 20 s, then every 30 s");
    // Another zone arrives: asked for at once, and the first wait is 5 s again.
    let other = Arc::new(CookedZoneSounds::clone(&sounds));
    asked.clear();
    for frame in 6_000..6_400 {
        follow(&mut mixer, &other, frame, &mut asked);
    }
    assert_eq!(asked, [6_000, 6_300]);
    // A landing that brings all but the night's bed: the rest play, and the night's is asked for after the wait.
    let mut mixer = Mixer::empty();
    mixer.follow(Some(&sounds));
    mixer.asked.retain(|&cue| cue != NIGHT);
    mixer.land();
    // The frame that takes the landing starts the wait, and the wait's last frame asks again.
    for _ in 0..ZONE_CUES_RETRY - 1 {
        mixer.follow(Some(&sounds));
        assert!(mixer.landing.is_none(), "nothing asked during the wait");
    }
    mixer.follow(Some(&sounds));
    assert_eq!(mixer.asked, [NIGHT]);
    assert!(mixer.system.cue_reach(MEADOW).is_some());
}

/// M6 line 51: the cues of a zone coming are asked for while it comes, beside the zone on stage's and those of its
/// that the mixer hasn't, as the thunder of a storm coming is (M6 Z3), so its arrival asks for nothing and its beds
/// play from its first frame.
#[test]
fn a_zone_coming_has_its_cues_asked_for_before_it_arrives() {
    let mut mixer = Mixer::empty();
    let coming = sounds();
    mixer.follow(None);
    assert!(mixer.landing.is_none(), "nothing on stage, nothing coming");
    mixer.follow_coming(None, std::slice::from_ref(&coming));
    assert_eq!(mixer.asked, coming.cues(), "the coming zone's cues, before it's on stage");
    mixer.land();
    mixer.follow_coming(None, std::slice::from_ref(&coming));
    for cue in coming.cues() {
        assert!(mixer.system.cue_reach(cue).is_some(), "{cue} in the mixer");
    }
    // It arrives: on stage, its own sounds, nothing coming. Nothing more is asked for.
    mixer.asked.clear();
    mixer.follow(Some(&coming));
    assert!(
        mixer.landing.is_none() && mixer.asked.is_empty(),
        "its arrival asks for nothing: {:?}",
        mixer.asked
    );
    // A zone on stage with another coming: the other's cues alone, those it hasn't, are asked for.
    let mut mixer = Mixer::empty();
    let here = sounds();
    mixer.follow(Some(&here));
    mixer.land();
    mixer.follow(Some(&here));
    const SURF: AssetId = AssetId::from_text("a7000000-0000-4000-8000-000000000009");
    let other = Arc::new(CookedZoneSounds {
        beds: vec![CookedSoundBed { cue: SURF, ..here.beds[0].clone() }],
        ..CookedZoneSounds::default()
    });
    mixer.follow_coming(Some(&here), std::slice::from_ref(&other));
    assert_eq!(mixer.asked, [SURF], "the coming zone's own cue alone");
}

/// A zone's cues leave the mixer once neither the zone on stage nor any coming names them (M6 line 51), and the
/// thunder once the weather can't strike: a neighbour prefetched and not gone to keeps nothing, while the zone on
/// stage keeps its own; left, it keeps nothing either, its streamed bed included.
#[test]
fn cues_no_zone_followed_names_leave_the_mixer() {
    let mut mixer = Mixer::empty();
    let here = sounds();
    mixer.follow(Some(&here));
    mixer.land();
    mixer.follow(Some(&here));
    assert!(mixer.streams.contains(&MEADOW), "its bed streams");
    const SURF: AssetId = AssetId::from_text("a7000000-0000-4000-8000-00000000000a");
    let other = Arc::new(CookedZoneSounds {
        beds: vec![CookedSoundBed { cue: SURF, ..here.beds[0].clone() }],
        ..CookedZoneSounds::default()
    });
    // A neighbour coming under a sky that may strike: its cue and the thunder are asked for, and held.
    mixer.strikes = true;
    mixer.follow_coming(Some(&here), std::slice::from_ref(&other));
    let mut asked = vec![SURF, THUNDER_CUE];
    asked.sort_unstable();
    assert_eq!(mixer.asked, asked);
    mixer.land();
    mixer.follow_coming(Some(&here), std::slice::from_ref(&other));
    assert!(mixer.system.holds_cue(SURF) && mixer.system.holds_cue(THUNDER_CUE));
    // It isn't gone to, and the sky clears: both leave, the zone's own stay, and nothing is asked for.
    mixer.strikes = false;
    mixer.asked.clear();
    mixer.follow(Some(&here));
    assert!(!mixer.system.holds_cue(SURF), "the neighbour's cue left");
    assert!(!mixer.system.holds_cue(THUNDER_CUE), "the thunder left");
    for cue in here.cues() {
        assert!(mixer.system.holds_cue(cue), "{cue} stays");
    }
    assert!(mixer.landing.is_none() && mixer.asked.is_empty(), "asked for {:?}", mixer.asked);
    // Coming again, it's asked for again.
    mixer.follow_coming(Some(&here), std::slice::from_ref(&other));
    assert_eq!(mixer.asked, [SURF]);
    mixer.land();
    // The zone left for nowhere: its cues leave too, its streamed bed with them.
    mixer.follow(None);
    for cue in here.cues().into_iter().chain([SURF]) {
        assert!(!mixer.system.holds_cue(cue), "{cue} left");
    }
    assert!(mixer.streams.is_empty(), "no stream held: {:?}", mixer.streams);
}

/// A cue leaving the mixer that a zone names again before its last voice ends stays, with nothing read again, and
/// one let go leaves on a frame that allocates nothing (M6 line 51's review): the meadow, left for a zone without
/// it, fades out; going back before it's silent keeps it, and leaving again lets it go once its fade has ended.
#[test]
fn a_leaving_cue_named_again_stays_and_one_let_go_allocates_nothing() {
    let mut walk = Walk { mixer: Mixer::empty(), ..Walk::new() };
    walk.stand(Vec3::ZERO, 30);
    walk.mixer.land();
    walk.stand(Vec3::ZERO, 90);
    assert!(walk.mixer.system.cue_voices(MEADOW).0 > 0, "the meadow plays");
    let here = Arc::clone(&walk.sounds);
    let beds = here.beds.iter().filter(|bed| bed.cue != MEADOW).cloned().collect();
    let without = Arc::new(CookedZoneSounds { beds, ..(*here).clone() });
    // Left for a zone without the meadow, and back before its fade has ended.
    walk.sounds = Arc::clone(&without);
    walk.stand(Vec3::ZERO, 10);
    assert!(walk.mixer.zone_cues.leaving.contains(&MEADOW), "the meadow fades, leaving");
    walk.mixer.asked.clear();
    walk.sounds = Arc::clone(&here);
    walk.stand(Vec3::ZERO, 120);
    let cues = &walk.mixer.zone_cues;
    assert!(cues.held.contains(&MEADOW) && cues.leaving.is_empty(), "held again: {:?}", cues.leaving);
    assert!(
        walk.mixer.landing.is_none() && walk.mixer.asked.is_empty(),
        "read again: {:?}",
        walk.mixer.asked
    );
    assert!(walk.mixer.system.holds_cue(MEADOW) && walk.mixer.streams.contains(&MEADOW));
    // Left again, for good: the frame after its fade has ended lets it go, allocating nothing.
    walk.sounds = without;
    let mut gone = None;
    for frame in 0..600 {
        walk.scene.step();
        let _packet = walk.scene.frame_packet(1.0, None, &mut ());
        walk.scene.end_frame();
        let sound = SceneSound {
            ambience: Some(Arc::clone(&walk.sounds)),
            listener: Listener { position: Vec3::ZERO, ..Listener::default() },
            ..walk.scene.sound()
        };
        let held = walk.mixer.system.holds_cue(MEADOW);
        // The mock records what it's asked; a real backend's taking a sound out allocates nothing.
        walk.mixer.system.backend_mut().reserve_calls(8);
        let ((), counts) = sapphire_core::alloc::count_in_scope(|| walk.mixer.follow(Some(&walk.sounds)));
        if held && !walk.mixer.system.holds_cue(MEADOW) {
            if sapphire_core::alloc::PER_THREAD_COUNTS {
                assert_eq!(counts.allocations, 0, "the frame the meadow left the mixer");
            }
            gone = Some(frame);
            break;
        }
        walk.mixer.update(&sound);
    }
    assert!(gone.is_some_and(|frame| frame > 0), "the meadow left once silent: {gone:?}");
    assert!(!walk.mixer.streams.contains(&MEADOW), "and its stream");
}

/// Round 5 of the review: a zone's missing cues are read together, so a sound a looped bed and a scatterer share is
/// held whole, as an effect's wins, whichever cue's ID sorts first; read alone, the bed's would be a loop's.
#[test]
fn a_sound_a_bed_and_a_scatterer_share_is_held_by_one_rule() {
    let shared = sound_of(MEADOW);
    for (bed, scatterer) in [(MEADOW, CHIRP), (CHIRP, MEADOW)] {
        let (_, mut looped, _) = cue(bed, true, None);
        let (_, mut once, _) = cue(scatterer, false, Some(30.0));
        looped.play = CueNode::one_of(vec![shared]);
        once.play = CueNode::one_of(vec![shared]);
        let together = ShowSounds { ambience: vec![bed, scatterer], ..ShowSounds::default() };
        let cues = [(bed, &looped), (scatterer, &once)];
        let uses = sound_uses(&together, &[], cues.into_iter(), None);
        assert_eq!(uses.of_sound(shared), SoundUse::Effect, "together, with {bed} looped");
        let alone = ShowSounds { ambience: vec![bed], ..ShowSounds::default() };
        let uses = sound_uses(&alone, &[], [(bed, &looped)].into_iter(), None);
        assert_eq!(uses.of_sound(shared), SoundUse::Loop { lead_in: 0 }, "the bed alone");
    }
}

/// M6 W8b's review: a stage whose weather may strike, with no zone on it, loads the weather's thunder through
/// `follow_zone`, and a strike's thunder is asked of the mixer, and plays, on the frame it comes due: its distance
/// over sound's speed after the strike.
#[test]
fn a_storm_with_no_zone_loads_the_thunder_and_plays_it_when_due() {
    thunder_when_due(true);
}

#[test]
fn a_forced_strike_on_a_clear_day_loads_and_keeps_its_thunder_until_playback() {
    thunder_when_due(false);
}

fn thunder_when_due(stormy: bool) {
    use sapphire_world::tod::weather::WeatherBlend;
    use sapphire_world::weather::lightning::{SPEED_OF_SOUND, Strike};
    let mut scene = Scene::new([[-0.5, 0.0, -0.5], [0.5, 2.0, 0.5]], false);
    scene.set_day(21.0, None);
    let storm = sapphire_world::weather::default_weather().state("storm").expect("a shipped state");
    if stormy {
        scene.set_weather_state(Some(WeatherBlend::settled(storm))).expect("a state");
    } else {
        scene.strike(Strike { at: 0.1, bearing: 0.0, distance: SPEED_OF_SOUND });
    }
    assert!(scene.sound().ambience.is_none(), "no zone's sounds");
    assert_eq!(scene.ambience_cues(), [THUNDER_CUE], "the thunder, with no zone");
    let thunder = Cue::from_document(include_str!("../../../../content/audio/ambience/thunder.cue.ron"))
        .expect("the shipped thunder");
    let sound = thunder.sounds()[0];
    let mut audio =
        OfflineAudio::with_loaded(Loaded { cues: Vec::new(), ..loaded() }, None).expect("a mixer");
    let mut asked: Vec<Vec<AssetId>> = Vec::new();
    let frame = |scene: &mut Scene, audio: &mut OfflineAudio, asked: &mut Vec<Vec<AssetId>>| {
        scene.step();
        let seconds = scene.frame_packet(1.0, None, &mut ()).time_seconds;
        scene.end_frame();
        audio
            .follow_with(scene, |missing| {
                asked.push(missing.ambience.clone());
                let (sender, receiver) = mpsc::channel();
                let tone = DecodedSound { sample_rate: 48_000, channels: 1, samples: vec![0.25; 4_800] };
                let cues = vec![(THUNDER_CUE, thunder.clone(), vec![(sound, Held::Whole(tone))])];
                sender.send(Ok(Loaded { cues, ..loaded() })).expect("sent");
                Ok(receiver)
            })
            .expect("follows");
        audio.update(DT, scene.sound(), CueSounds::NONE);
        audio.mix(DT);
        seconds
    };
    // Asked for on the first frame, landed on the second.
    frame(&mut scene, &mut audio, &mut asked);
    let now = frame(&mut scene, &mut audio, &mut asked);
    assert_eq!(asked, [vec![THUNDER_CUE]], "asked for once");
    // A strike 343 m off, a hundredth of a second ahead: its thunder comes a second after it.
    let strike = Strike { at: now + 0.01, bearing: 0.0, distance: SPEED_OF_SOUND };
    let strike = if stormy {
        scene.strike(strike);
        strike
    } else {
        Strike { at: 0.1, ..strike }
    };
    let due = strike.at + f64::from(strike.thunder_delay());
    let mut heard = None;
    for _ in 0..120 {
        let (before, played) = (audio.thunders_asked(), audio.stats().cues_played);
        let seconds = frame(&mut scene, &mut audio, &mut asked);
        if scene.lightning().thunders().any(|thunder| thunder.distance == strike.distance) {
            assert!(audio.thunders_asked() > before, "asked of the mixer on its frame");
            assert!(audio.stats().cues_played > played, "and played");
            heard = Some(seconds);
        }
    }
    let heard = heard.expect("the thunder came");
    assert!(heard >= due && heard - due < f64::from(DT) + 1e-6, "due at {due}, heard at {heard}");
    assert_eq!(audio.thunders_asked(), scene.lightning_stats().thunders, "every thunder due asked for");
    assert_eq!(asked.len(), 1, "nothing asked again");
}
