//! M6 U10's loudness gate: committed fights heard as the game hears them, through the shipped cue table, mix, score
//! and voice lines on the real mixer with no device, metered by BS.1770 against each output profile's loudness.
//!
//! - `fight` is a string of hits on the warrior: effects over the score.
//! - `dodge-counter` is a perfect dodge and its counter: the dodge's line, which ducks the music, then hits.
//! - `melee-play` is a long played melee: steps, swings, hits and falls, a minute and more.
//!
//! Exit test 13's renders join them (M6 U16, docs/m6-exit-run.md):
//!
//! - `arena-boss`, the arena's boss fight, its second wind's `tolling` in place of `running`.
//! - `ward-whole-walk`, the Lantern Ward's whole walk as the game's flow plays it (`zero_hitches` and `wins_the_ward`
//!   play the same file): four encounters and the guide's conversation. The conversation is held where the run
//!   applied its choice, as the game holds its steps while one is open: the greeting spoken to its end over the
//!   score, then [`READING_SECONDS`] for the lines it has no voice for. The court's gate cutscene is left out: it
//!   runs on the real clock with no steps, and the render holds only for the conversation.
//! - `district-encounter`, the benchmark district's fight (`district-fight` in `bench/scale.ron`), with
//!   `district-ultimate` beside it, the same fight with the heroine's ultimate (`fight-ships`, which benches it with
//!   `--cues`). The district is the zone code builds (`sapphire_synthetic_zone`), so it needs no cook.
//!
//! The score plays the phase the game asks of it (`game_combat::cues`' rule: `running` while an encounter runs or in a
//! duel, `cleared` once all are, `waiting` before and between, a boss's named phase in place of `running`), and the
//! listener stands where the game's camera does, behind the player and above. A fight's sounds are what its
//! simulation's cues fire: a footstep is the move's `step` cue, as for a fighter whose graph presentation doesn't play
//! (the app's graphs' contact markers need their poses). Each render is the replay's whole length. A render that
//! misses its profile is fixed in the mix's master gain for that profile (`content/audio/game.mix.ron`), never here.
//! `--nocapture` prints every reading.

#![allow(clippy::print_stdout, reason = "the readings are what a sound designer tunes the mix's gains by")]

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, OnceLock};

use sapphire_assets::AssetId;
use sapphire_assets::cue::{Bus, Cue, SILENCE_DB};
use sapphire_assets::mix::{DuckFollow, LOUDNESS_TOLERANCE_LU, Mix, OutputProfile};
use sapphire_assets::mouth::MouthCurve;
use sapphire_assets::score::Score;
use sapphire_assets::sound::{DecodedSound, Sound};
use sapphire_assets::voice::VoiceLines;
use sapphire_audio::loudness::{Loudness, measure};
use sapphire_audio::{
    AudioFrame, AudioSystem, CueRng, CueTarget, DynamicRange, HeardLine, Holding, KiraBackend,
    LIMITER_CEILING_DB, LineKey, Listener, MusicRequest, OfflineOutput, PAUSE_SNAPSHOT, SoundUses,
    SpeechRequest, UsedBy,
};
use sapphire_camera::{CameraDirector, CameraTuning};
use sapphire_cues::{CueDispatcher, CueStep, CueTable, Stand, actor_emitter};
use sapphire_gameplay::replay::{
    ARCHITECTURE, ChecksumFile, Player, Replay, ReplayCommand, Scenario, Trail, checksums_file_name,
};
use sapphire_gameplay::{EncounterPhase, Simulation};
use sapphire_math::{Mat4, Vec3};
use sapphire_moves::EnemyPhase;
use sapphire_time::ScaledClock;
use sapphire_vfx::{EffectLibrary as VfxLibrary, VfxBudget, VfxWorld};
use sapphire_world::screen_effects::{EffectLibrary as ScreenLibrary, EffectStack};

const RATE: u32 = 48_000;
const FRAME: f32 = 1.0 / 60.0;
/// A frame's samples, in stereo.
const BLOCK: usize = RATE as usize / 60 * 2;
/// U10's fights, and exit test 13's boss.
const FIGHTS: [&str; 4] = ["fight", "dodge-counter", "melee-play", "arena-boss"];
/// The ward's whole walk, with the guide's conversation in it.
const WARD: &str = "ward-whole-walk";
/// The district's fight, and the same fight as it ships, with the ultimate.
const DISTRICT: [&str; 2] = ["district-encounter", "district-ultimate"];
/// Where the game's camera hears from: this far behind the player, and this high.
const BEHIND: f32 = 4.0;
const ABOVE: f32 = 1.6;
/// How far Night must narrow a render's loudness range (m6-plan's U10).
const NIGHT_NARROWS_LU: f64 = 6.0;
/// The phase the score plays while an encounter runs, and in a duel (`sapphire_stage::audio::RUNNING`).
const RUNNING: &str = "running";
/// The guide's voiced line (`content/dialogue/ward_guide.dialogue.ron`'s `greet`), the only one of the
/// conversation's with a voice.
const GUIDE_LINE: &str = "guide_greet";
/// How long the conversation stays open past its voiced line: its three other lines (the question, the thanks and the
/// farewell) read at about two seconds each, the choice among them. Nothing authors a line's time on screen.
const READING_SECONDS: usize = 6;
/// Longest a voiced line may take to be heard to its end before the render gives up on it.
const LONGEST_LINE_SECONDS: usize = 30;
/// How far a duck may fall short of its rule and still be the rule's, in decibels: two of the mixer's steps. A moving
/// bus gain is sent again once it's 0.05 dB from the last sent (`GAIN_STEP_DB`), and the render with no rule sends its
/// gain at rest, exactly, so a reading is within one step of the duck the mixer worked out.
const DUCK_TOLERANCE_DB: f32 = 0.1;
/// The decoded audio Mobile-Low's mixer may hold (engine-spec §3.4, "Decoded audio the mixer holds": 96, 64, 40 and
/// 24 MiB down the tiers), the least of the four rows.
const DECODED_ROW_BYTES: u64 = 24 << 20;
/// The frames before a held frame whose mouth must be past the rule's `full_at` too: the hold reads a frame once the
/// rule has had that frame's update and this many before it at full drive. Each update takes the duck
/// `1 - e^(-dt/0.02)` of the way, the shipped attack's time constant at 60 Hz: 0.565, leaving 0.435 of it. Within
/// [`DUCK_TOLERANCE_DB`] of the music's 9 dB is 0.435^n at most 0.011, six updates (n at least 5.4); of the effects'
/// 4 dB, 0.025, five. So six updates in all: this frame and the five before it.
const ATTACK_LAG_FRAMES: usize = 5;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Every scenario the replay runner plays (`sapphire_replay::SCENARIOS`): the game's, those with a script among them,
/// with the zones code builds handed to them, so the district's fight plays here with no cook of it.
static SCENARIOS: LazyLock<Vec<Scenario>> = LazyLock::new(|| {
    let zones = sapphire_synthetic_zone::ZONES;
    sapphire_script::scenarios::ALL.iter().map(|scenario| Scenario { zones, ..*scenario }).collect()
});

/// Every source under `folder` with a sidecar, by the ID its sidecar gives it.
fn sources_in(folder: &Path, found: &mut HashMap<AssetId, PathBuf>) {
    for entry in fs::read_dir(folder).expect("reads") {
        let path = entry.expect("reads").path();
        if path.is_dir() {
            sources_in(&path, found);
        } else if let Some(source) = path.to_str().and_then(|path| path.strip_suffix(".meta")) {
            let sidecar = fs::read_to_string(&path).expect("reads");
            let id = sidecar.split('"').nth(3).expect("type, then id").parse().expect("an ID");
            found.insert(id, PathBuf::from(source));
        }
    }
}

/// What the shipped table plays, read from its sources: the documents as they ship and the sounds cooked, with
/// how the game holds each (M6 U8b), and decoded.
struct Shipped {
    table: CueTable,
    mix: Mix,
    score: (AssetId, Score),
    voices: Vec<VoiceLines>,
    cues: Vec<(AssetId, Cue)>,
    sounds: Vec<(AssetId, Arc<Sound>, Holding, DecodedSound)>,
    mouths: Vec<(AssetId, MouthCurve)>,
}

static SHIPPED: LazyLock<Shipped> = LazyLock::new(|| {
    let mut sources = HashMap::new();
    for folder in ["content/audio", "content/vo", "content/third_party"] {
        sources_in(&repo().join(folder), &mut sources);
    }
    let text =
        |id: AssetId| fs::read_to_string(&sources[&id]).unwrap_or_else(|error| panic!("{id}: {error}"));
    let table = sapphire_cues::default_table();
    let mix = Mix::from_document(&text(table.mix().expect("the table names its mix"))).expect("the mix");
    let score_id = table.music().expect("the table names its score");
    let score = Score::from_document(&text(score_id)).expect("the score");
    let voices: Vec<VoiceLines> =
        table.voices().iter().map(|&id| VoiceLines::from_document(&text(id)).expect("voice lines")).collect();
    let mut cue_ids = table.sound_cues();
    cue_ids.extend(voices.iter().flat_map(|lines| lines.lines.iter().map(|line| line.cue)));
    cue_ids.sort_unstable();
    cue_ids.dedup();
    let cues: Vec<(AssetId, Cue)> =
        cue_ids.iter().map(|&id| (id, Cue::from_document(&text(id)).expect("a cue"))).collect();
    // Each sound with whether its cue speaks, and how the game uses it, by the stage's rule (`SoundUses`): a cue
    // the table names is an effect's, a voice line's too.
    let effect_cues = table.sound_cues();
    let users = cues
        .iter()
        .map(|(id, cue)| (UsedBy::of_cue(effect_cues.contains(id)), cue.sounds()))
        .chain([(UsedBy::Score, score.sounds().collect())]);
    let uses = SoundUses::of(users);
    let mut sound_ids: Vec<(AssetId, bool)> = cues
        .iter()
        .flat_map(|(_, cue)| cue.sounds().into_iter().map(move |sound| (sound, cue.bus == Bus::Voice)))
        .chain(score.sounds().map(|sound| (sound, false)))
        .collect();
    // A sound a voiced cue says is analyzed for its mouth.
    sound_ids.sort_unstable_by_key(|&(id, voiced)| (id, !voiced));
    sound_ids.dedup_by_key(|(id, _)| *id);
    let mut sounds = Vec::new();
    let mut mouths = Vec::new();
    for (id, voiced) in sound_ids {
        let used = uses.of_sound(id);
        let sound = Sound::from_vorbis(fs::read(&sources[&id]).expect("reads")).expect("a sound");
        let decoded = sound.decode().expect("decodes");
        if voiced {
            mouths.push((id, MouthCurve::analyze(&decoded)));
        }
        let holding = Holding::of(&sound, used);
        sounds.push((id, Arc::new(sound), holding, decoded));
    }
    Shipped { table, mix, score: (score_id, score), voices, cues, sounds, mouths }
});

/// How the player hears it: the output profile, the dynamic range and the overall volume, a share of full; and
/// whether every sound is decoded whole, as before M6 U8b, rather than the stems and lines streamed as the game
/// holds them.
#[derive(Clone, Copy, Debug)]
struct Heard {
    profile: OutputProfile,
    range: DynamicRange,
    volume: f32,
    decoded: bool,
}

impl Heard {
    const fn at(profile: OutputProfile, range: DynamicRange) -> Self {
        Self { profile, range, volume: 1.0, decoded: false }
    }
}

/// The mixer, with everything the shipped table plays, through `mix`, heard as `heard` says.
fn mixer(heard: Heard, mix: &Mix) -> AudioSystem<KiraBackend<OfflineOutput>> {
    let shipped = &*SHIPPED;
    let backend = KiraBackend::<OfflineOutput>::new(RATE).expect("a supported sample rate");
    let mut audio = AudioSystem::new(backend);
    audio.set_mix(mix).expect("the mix checks");
    audio.set_output_profile(heard.profile);
    audio.set_dynamic_range(heard.range);
    audio.set_volume(heard.volume);
    for (id, sound, holding, decoded) in &shipped.sounds {
        if holding.streams() && !heard.decoded {
            audio.add_streamed_sound(*id, Arc::clone(sound));
        } else {
            audio.add_sound(*id, decoded);
        }
    }
    for (id, cue) in &shipped.cues {
        audio.add_cue(*id, cue.clone());
    }
    for (id, mouth) in &shipped.mouths {
        audio.add_mouth(*id, mouth.clone());
    }
    let (id, score) = &shipped.score;
    audio.add_score(*id, score.clone());
    for lines in &shipped.voices {
        audio.add_voice_lines(lines).expect("voice lines");
    }
    assert!(audio.set_voice_language("en"));
    audio
}

/// A frame's mix into `block`, the streams' rings filled first for the time a device's pace gives the audio-IO
/// worker, since a render runs faster than real time.
fn mix_into(audio: &mut AudioSystem<KiraBackend<OfflineOutput>>, block: &mut [f32]) {
    // False with nothing streamed.
    let _settled = audio.backend_mut().settle_streams();
    audio.backend_mut().output_mut().render_into(block);
}

/// The phase the game asks of the score for `sim` (`game_combat::cues`' `music_phase` and `boss_phase`, which this
/// crate can't link): `running` while any of its zone's encounters runs, `cleared` once every one has, `waiting`
/// before and between, and always `running` in a duel; a boss's named phase, the last its health is past, in place of
/// `running`. A copy of the game's rule: change both together.
fn music_of(sim: &Simulation, score: AssetId) -> MusicRequest<'static> {
    let phase = match sim.zone() {
        None => RUNNING,
        Some(zone) => {
            let encounters = zone.encounters();
            if encounters.iter().any(|encounter| encounter.phase() == EncounterPhase::Running) {
                RUNNING
            } else if !encounters.is_empty()
                && encounters.iter().all(|encounter| encounter.phase() == EncounterPhase::Cleared)
            {
                "cleared"
            } else {
                "waiting"
            }
        }
    };
    let library = sim.move_library();
    let boss = sim.actors().find_map(|actor| {
        let set = actor.moves.set.filter(|_| !actor.fighter.is_defeated())?;
        let mind = library.mind(set).filter(|mind| mind.boss().is_some())?;
        let past = library.phases(Some(set)).phase_of(actor.fighter.health(), actor.fighter.max_health())?;
        let crossed = mind.phases().get(..usize::from(past)).unwrap_or_default();
        crossed.iter().rev().find_map(EnemyPhase::name)
    });
    MusicRequest { score, phase, instead: boss.filter(|_| phase == RUNNING) }
}

/// The tick a replay's conversation closed on, if it has one: the boundary its first dialogue effect, the choice
/// someone made, was applied at. The game holds its steps while a conversation is open, so the whole of it fell there.
fn conversation_of(replay: &Replay) -> Option<u32> {
    replay
        .commands()
        .iter()
        .find_map(|&(tick, command)| matches!(command, ReplayCommand::Dialogue(_)).then_some(tick))
}

/// What a render heard.
struct Rendered {
    /// Interleaved stereo, when kept.
    samples: Vec<f32>,
    /// Each frame's music and effects buses as their meters read after it, RMS in decibels, the gain sent each bus
    /// (its duck among it) added.
    buses: Vec<[f32; 2]>,
    /// Each voice line heard, with the frame it started on: the fights' lines as the update lists them, and the
    /// conversation's greeting from the frame it's first heard to the frame it ends.
    lines: Vec<(usize, HeardLine)>,
    /// Each frame's drive of the ducking rule, as the mixer works it out: the widest mouth of the voice lines playing
    /// over the rule's `full_at`, at most 1.
    drives: Vec<f32>,
    /// The most decoded audio the mixer held after any frame, the streams' rings among it.
    decoded_most: u64,
    /// The run's checksum at every tick.
    trail: Trail,
}

/// The frames a render hears, one at a time.
struct Ear {
    keep: bool,
    block: Vec<f32>,
    samples: Vec<f32>,
    buses: Vec<[f32; 2]>,
    lines: Vec<(usize, HeardLine)>,
    drives: Vec<f32>,
    decoded_most: u64,
}

impl Ear {
    fn new(keep: bool) -> Self {
        Self {
            keep,
            block: vec![0.0; BLOCK],
            samples: Vec::new(),
            buses: Vec::new(),
            lines: Vec::new(),
            drives: Vec::new(),
            decoded_most: 0,
        }
    }

    /// One frame: the update, then its mix.
    fn hear(
        &mut self,
        audio: &mut AudioSystem<KiraBackend<OfflineOutput>>,
        frame: &AudioFrame<'_>,
        random: &mut CueRng,
    ) {
        audio.update(frame, random);
        let at = self.buses.len();
        self.lines.extend(audio.heard_lines().iter().map(|line| (at, *line)));
        mix_into(audio, &mut self.block);
        if self.keep {
            self.samples.extend_from_slice(&self.block);
        }
        let level = |bus: Bus| audio.bus_level(bus.index()).map_or(SILENCE_DB, |level| level.rms_db);
        self.buses.push([level(Bus::Music), level(Bus::Sfx)]);
        let shipped = &*SHIPPED;
        let (_, full_at) = rule_of(&shipped.mix, Bus::Music);
        let drive = audio
            .playing()
            .filter(|voice| voice.real && voice.bus == Bus::Voice)
            .map(|voice| {
                shipped
                    .mouths
                    .iter()
                    .find(|(id, _)| *id == voice.sound)
                    .map_or(1.0, |(_, mouth)| mouth.at(voice.seconds as f32).open / full_at)
            })
            .fold(0.0, f32::max);
        self.drives.push(drive.min(1.0));
        self.decoded_most = self.decoded_most.max(audio.stats().decoded_bytes);
    }
}

/// How long a session waits in the score's calm before the fight, and how long it's paused after.
const CALM_SECONDS: usize = 20;

/// `tests/replays/<replay>.sreplay`'s sound, from its first step to its last, interleaved stereo; as a session,
/// with [`CALM_SECONDS`] of the score's `waiting` before it, as before an encounter, and as long paused after it,
/// the score's last phase held under the mix's `pause` as a player's menu holds it.
fn render(replay: &str, heard: Heard, session: bool) -> Vec<f32> {
    render_with(replay, heard, session, &SHIPPED.mix, true).samples
}

/// [`render`] through `mix`, keeping the samples only if `keep`.
fn render_with(replay: &str, heard: Heard, session: bool, mix: &Mix, keep: bool) -> Rendered {
    let shipped = &*SHIPPED;
    let bytes = fs::read(repo().join("tests/replays").join(format!("{replay}.sreplay"))).expect("committed");
    let replay_file = Replay::decode(&bytes).expect("reads");
    let mut conversation = if replay == WARD { conversation_of(&replay_file) } else { None };
    let mut player = Player::new(replay_file, &SCENARIOS).expect("sets up");
    let effects = VfxLibrary::default_effects();
    let presets = ScreenLibrary::default_effects();
    let tuning = CameraTuning::default_tuning();
    let mut cues = CueDispatcher::new(&shipped.table, &effects, &presets, &tuning).expect("resolves");
    let mut vfx = VfxWorld::new(effects, VfxBudget::DESKTOP_HIGH, 7);
    let mut world = ScaledClock::new();
    let mut screen = EffectStack::new(world.new_local_clock());
    let mut camera = CameraDirector::new(tuning, 7).expect("valid");
    let mut audio = mixer(heard, mix);
    let mut random = CueRng::new(7);
    let mut emitters = Vec::with_capacity(16);
    let mut ear = Ear::new(keep);
    let score = shipped.score.0;
    let mut listener = Listener::default();
    let mut music = music_of(player.simulation(), score);
    if session {
        let calm = MusicRequest { phase: "waiting", instead: None, ..music };
        for _ in 0..CALM_SECONDS * 60 {
            let frame = AudioFrame { music: Some(calm), ..AudioFrame::new(FRAME, Listener::default()) };
            ear.hear(&mut audio, &frame, &mut random);
        }
    }
    let mut steps = 0;
    loop {
        if conversation == Some(steps) {
            conversation = None;
            // The guide's greeting, asked every frame the conversation shows it, as the game's dialogue runner asks,
            // until it's been heard to its end; then the conversation's other lines, read with no voice.
            let speech = SpeechRequest {
                line: LineKey::of(GUIDE_LINE),
                serial: 1,
                target: CueTarget::Flat,
                held: false,
            };
            let mut spoke = None;
            for frame in 0.. {
                assert!(
                    frame < LONGEST_LINE_SECONDS * 60,
                    "{replay}: the guide's line was never heard to its end"
                );
                let asked = AudioFrame {
                    emitters: &emitters,
                    speech: Some(speech),
                    music: Some(music),
                    ..AudioFrame::new(FRAME, listener)
                };
                ear.hear(&mut audio, &asked, &mut random);
                let heard_at = ear.buses.len() - 1;
                match (spoke, audio.speaking().is_some()) {
                    (None, true) => spoke = Some(heard_at),
                    (Some(start), false) => {
                        let seconds = (heard_at - start) as f32 / 60.0;
                        ear.lines.push((start, HeardLine { line: LineKey::of(GUIDE_LINE), seconds }));
                        break;
                    }
                    _ => {}
                }
            }
            for _ in 0..READING_SECONDS * 60 {
                let read = AudioFrame {
                    emitters: &emitters,
                    music: Some(music),
                    ..AudioFrame::new(FRAME, listener)
                };
                ear.hear(&mut audio, &read, &mut random);
            }
        }
        if !player.step() {
            break;
        }
        steps += 1;
        world.tick();
        screen.tick(&world);
        let sim = player.simulation();
        let stand_of = |actor| Stand::of(sim, actor);
        let mut step = CueStep {
            vfx: &mut vfx,
            screen: &mut screen,
            presets: &presets,
            shakes: &mut camera,
            view_projection: Mat4::IDENTITY,
            stand_of: &stand_of,
        };
        cues.read_step(sim.tick(), sim.cues(), &mut step);
        cues.advance_effects(sim, &mut vfx);
        emitters.clear();
        emitters.extend(sim.actors().map(|actor| actor_emitter(&actor)));
        let lead = player.cast().first().copied();
        let stands =
            sim.actors().find(|actor| Some(actor.id) == lead).map_or(Vec3::ZERO, |actor| actor.position);
        listener =
            Listener { position: stands + Vec3::new(0.0, ABOVE, -BEHIND), forward: Vec3::Z, up: Vec3::Y };
        music = music_of(sim, score);
        let frame = AudioFrame {
            emitters: &emitters,
            cues: cues.sounds(),
            lines: cues.lines(),
            music: Some(music),
            ..AudioFrame::new(FRAME, listener)
        };
        ear.hear(&mut audio, &frame, &mut random);
        cues.end_frame(FRAME, &mut ());
    }
    assert_eq!(conversation, None, "{replay}: its conversation falls past its last step");
    if session {
        let snapshots = [PAUSE_SNAPSHOT];
        for _ in 0..CALM_SECONDS * 60 {
            let frame = AudioFrame {
                snapshots: &snapshots,
                music: Some(music),
                ..AudioFrame::new(FRAME, Listener::default())
            };
            ear.hear(&mut audio, &frame, &mut random);
        }
    }
    let Ear { samples, buses, lines, drives, decoded_most, .. } = ear;
    Rendered { samples, buses, lines, drives, decoded_most, trail: player.finish().trail }
}

fn read(replay: &str, heard: Heard, session: bool) -> Loudness {
    let loudness = measure(&render(replay, heard, session), RATE);
    let what = if session { "a session of " } else { "" };
    let Heard { profile, range, volume, .. } = heard;
    println!(
        "{what}{replay}, {profile:?}, {range:?}, volume {volume}: {:.2} LUFS, range {:.2} LU, true peak {:.2} dBTP, \
         {:.1} s",
        loudness.integrated_lufs,
        loudness.range_lu,
        loudness.true_peak_db,
        (loudness.blocks + 3) as f64 / 10.0
    );
    loudness
}

/// Where each of `replays` misses its profile's loudness or the limiter's ceiling, under every dynamic range.
fn loudness_misses(replays: &[&str]) -> Vec<String> {
    let mut misses = Vec::new();
    for replay in replays {
        for profile in OutputProfile::ALL {
            for range in DynamicRange::ALL {
                let heard = read(replay, Heard::at(profile, range), false);
                let target = f64::from(profile.loudness_lufs());
                if (heard.integrated_lufs - target).abs() > f64::from(LOUDNESS_TOLERANCE_LU) {
                    misses.push(format!(
                        "{replay} through {profile:?} under {range:?} reads {:.2} LUFS against {target}",
                        heard.integrated_lufs
                    ));
                }
                if heard.true_peak_db > f64::from(LIMITER_CEILING_DB) {
                    misses.push(format!(
                        "{replay} through {profile:?} under {range:?} peaks at {:.2} dBTP",
                        heard.true_peak_db
                    ));
                }
            }
        }
    }
    misses
}

/// Each render plays within ±2 LU of its profile's loudness under every dynamic range, with no true peak over the
/// limiter's ceiling. `Wide` is the mix as authored, which the profiles' gains are set by: a range compresses
/// toward the profile's loudness, so a miss under it alone would hide a mix twice as far off. The ceiling is on the
/// true peak, which is never under the sample peak, so the sample peak is held to it as well.
#[test]
fn each_fight_plays_at_its_profiles_loudness() {
    let misses = loudness_misses(&FIGHTS);
    assert!(misses.is_empty(), "set the profile's `volume_db` in game.mix.ron:\n{}", misses.join("\n"));
}

/// Exit test 13's ward (M6 U16): the whole walk with the guide's conversation, by [`each_fight_plays_at_its_profiles_loudness`]'s
/// rule.
#[test]
fn the_wards_walk_with_its_conversation_plays_at_its_profiles_loudness() {
    let misses = loudness_misses(&[WARD]);
    assert!(misses.is_empty(), "set the profile's `volume_db` in game.mix.ron:\n{}", misses.join("\n"));
}

/// Exit test 13's district (M6 U16): its fight and the fight as it ships, by
/// [`each_fight_plays_at_its_profiles_loudness`]'s rule.
#[test]
fn the_district_fight_plays_at_its_profiles_loudness() {
    let misses = loudness_misses(&DISTRICT);
    assert!(misses.is_empty(), "set the profile's `volume_db` in game.mix.ron:\n{}", misses.join("\n"));
}

/// How far the mix's ducking rule takes `bus` down at its fullest, and the share of the way a voice line's mouth
/// at `open` takes it.
fn rule_of(mix: &Mix, bus: Bus) -> (f32, f32) {
    let rule =
        mix.ducking.iter().find(|rule| rule.when == "voice").expect("the shipped mix ducks under a voice");
    let name = format!("{bus:?}").to_lowercase();
    let gain_db = rule.duck.iter().find(|target| target.bus == name).map_or(0.0, |target| target.gain_db);
    let DuckFollow::Envelope { full_at } = rule.follow else { return (gain_db, 1.0) };
    (gain_db, full_at)
}

/// The most the mouth of the line `line` opens, from its sound's curve: its cue in each voice language, every
/// sound it may pick.
fn widest_mouth(line: HeardLine) -> f32 {
    let shipped = &*SHIPPED;
    let cues = shipped
        .voices
        .iter()
        .flat_map(|lines| &lines.lines)
        .filter(|voiced| LineKey::of(&voiced.key) == line.line)
        .map(|voiced| voiced.cue);
    let sounds: Vec<AssetId> = cues
        .flat_map(|id| shipped.cues.iter().find(|(cue, _)| *cue == id).expect("a line's cue").1.sounds())
        .collect();
    shipped
        .mouths
        .iter()
        .filter(|(id, _)| sounds.contains(id))
        .flat_map(|(_, mouth)| (0..mouth.frames.len()).map(|frame| mouth.at(frame as f32 / 60.0).open))
        .fold(0.0, f32::max)
}

/// `replay` rendered at Home under Wide through the shipped mix, its samples not kept: once, for every test that reads
/// it (the duck's and the runs').
fn shipped_render(replay: &str) -> Arc<Rendered> {
    /// Each replay's render, made by the first test to ask for it while the others wait for it.
    type Renders = HashMap<String, Arc<OnceLock<Arc<Rendered>>>>;
    static RENDERS: LazyLock<Mutex<Renders>> = LazyLock::new(Mutex::default);
    let once = Arc::clone(RENDERS.lock().expect("no render panicked").entry(replay.to_owned()).or_default());
    let heard = Heard::at(OutputProfile::Home, DynamicRange::Wide);
    Arc::clone(once.get_or_init(|| Arc::new(render_with(replay, heard, false, &SHIPPED.mix, false))))
}

/// Exit test 13's renders (M6 U16): under every voice line in them, the music and the effects go down by at least
/// the mix's ducking rule, as far as the line's mouth opens (the rule is full from its `full_at` up). Each is
/// rendered twice at Home under Wide, as shipped and with the rule taken out, the same frames either way: each bus's
/// meter reads before its gain, and the gain sent is added, so a frame's difference between the two is the duck the
/// mixer sent the bus (that kira applies a sent gain is `sapphire_audio`'s `tests/desk.rs`). The profiles and ranges
/// act after the buses, on the master, so a duck is the same through either profile. Two readings a line and bus:
/// the deepest duck over the line, against the rule scaled by its widest mouth; and every frame whose mouth has been
/// past `full_at` for this frame's update and the [`ATTACK_LAG_FRAMES`] before it, held at the full rule; where a bus
/// is heard under a line whose mouth reaches `full_at`, the hold reads at least one frame. A frame whose mouth is
/// between nothing and `full_at` is held only by the line's deepest reading: holding it frame by frame would copy the
/// mixer's own approach to its drive. A frame where a bus is silent in both
/// says nothing of its duck; a line with nothing on the effects bus under it is listed as such. Each render hears a
/// line, the ward's walk the guide's greeting. The most decoded audio the mixer held at any frame is held to
/// Mobile-Low's row, the least of the four tiers'.
#[test]
fn under_every_line_the_music_and_effects_duck_by_the_rule() {
    let shipped = &*SHIPPED;
    let flat = Mix { ducking: Vec::new(), ..shipped.mix.clone() };
    let heard = Heard::at(OutputProfile::Home, DynamicRange::Wide);
    let guide = LineKey::of(GUIDE_LINE);
    let mut misses = Vec::new();
    for replay in [FIGHTS[3], WARD, DISTRICT[0], DISTRICT[1]] {
        let ducked = shipped_render(replay);
        let undone = render_with(replay, heard, false, &flat, false);
        assert_eq!(ducked.buses.len(), undone.buses.len(), "{replay}: the same frames either way");
        assert_eq!(ducked.lines.len(), undone.lines.len(), "{replay}: the same lines either way");
        assert!(!ducked.lines.is_empty(), "{replay}: a render of exit test 13 hears a voice line");
        if replay == WARD {
            assert!(
                ducked.lines.iter().any(|(_, line)| line.line == guide),
                "{replay}: the guide's greeting is heard"
            );
        }
        if ducked.decoded_most > DECODED_ROW_BYTES {
            misses.push(format!("{replay}: the mixer held {} bytes decoded", ducked.decoded_most));
        }
        println!(
            "{replay}: {} voice lines, {} bytes decoded at most",
            ducked.lines.len(),
            ducked.decoded_most
        );
        for &(start, line) in &ducked.lines {
            let end = (start + (line.seconds * 60.0).ceil() as usize).min(ducked.buses.len());
            let open = widest_mouth(line);
            let what = if line.line == guide { "the guide's greeting" } else { "a line" };
            for (place, bus) in [Bus::Music, Bus::Sfx].into_iter().enumerate() {
                let (gain_db, full_at) = rule_of(&shipped.mix, bus);
                let wanted = gain_db * (open / full_at).min(1.0);
                let duck = |frame: usize| {
                    (ducked.buses[frame][place] > SILENCE_DB && undone.buses[frame][place] > SILENCE_DB)
                        .then(|| ducked.buses[frame][place] - undone.buses[frame][place])
                };
                let deepest = (start..end).filter_map(duck).reduce(f32::min);
                let settled: Vec<(usize, f32)> = (start.max(ATTACK_LAG_FRAMES)..end)
                    .filter(|&frame| {
                        ducked.drives[frame - ATTACK_LAG_FRAMES..=frame].iter().all(|&d| d >= 1.0)
                    })
                    .filter_map(|frame| duck(frame).map(|duck| (frame, duck)))
                    .collect();
                let shallowest = settled.iter().map(|&(_, duck)| duck).reduce(f32::max);
                println!(
                    "  {replay}: {what} of {:.2} s from frame {start}, its mouth {open:.2} open at most: {bus:?} {} \
                     against the rule's {wanted:.2} dB; {} frames past full_at, {}",
                    line.seconds,
                    deepest
                        .map_or_else(|| "silent under it".to_owned(), |deepest| format!("{deepest:.2} dB")),
                    settled.len(),
                    shallowest.map_or_else(
                        || "none heard".to_owned(),
                        |shallowest| format!("the shallowest {shallowest:.2} dB against {gain_db:.2}")
                    ),
                );
                if let Some(deepest) = deepest
                    && deepest > wanted + DUCK_TOLERANCE_DB
                {
                    misses.push(format!(
                        "{replay}: {bus:?} goes {deepest:.2} dB down under {what} from frame {start}, where the \
                         rule asks {wanted:.2}"
                    ));
                }
                if deepest.is_some() && open >= full_at && settled.is_empty() {
                    misses.push(format!(
                        "{replay}: {bus:?} is heard under {what} from frame {start}, its mouth reaching full_at, \
                         but no frame is past full_at for {} updates",
                        ATTACK_LAG_FRAMES + 1
                    ));
                }
                if let Some(&(frame, duck)) =
                    settled.iter().find(|&&(_, duck)| duck > gain_db + DUCK_TOLERANCE_DB)
                {
                    misses.push(format!(
                        "{replay}: {bus:?} is {duck:.2} dB down at frame {frame} under {what} from frame {start}, \
                         its mouth past full_at for {} updates, where the rule asks {gain_db:.2}",
                        ATTACK_LAG_FRAMES + 1
                    ));
                }
            }
        }
    }
    assert!(misses.is_empty(), "{}", misses.join("\n"));
}

/// Every committed replay, rendered as the duck and loudness renders are made, is its committed run: its checksums,
/// this architecture's, every tick (M6 U16). So the renders are of the runs recorded, the ward's walk held at its
/// conversation among them. The mixer can't move a run: `xtask/layers.toml`'s `[simulation]` keeps the mixer
/// (`sapphire_audio`, kira, cpal) out of the simulation's crates, the cue dispatcher and the stage are a layer above
/// them, and the harness's `Player::step` takes nothing from the sound; the
/// app's `--cues` lanes are the runs heard in the app. Each replay needs this architecture's checksums.
/// The most decoded audio the mixer held, over every replay, is held to Mobile-Low's row too.
#[test]
fn every_render_is_its_committed_run() {
    let dir = repo().join("tests/replays");
    let text = fs::read_to_string(dir.join(checksums_file_name(ARCHITECTURE))).expect("this architecture's");
    let recorded = ChecksumFile::parse(&text).expect("reads");
    assert_eq!(recorded.architecture(), ARCHITECTURE, "checksum file architecture");
    let mut names: Vec<String> = fs::read_dir(&dir)
        .expect("reads")
        .filter_map(|entry| {
            let name = entry.expect("reads").file_name().into_string().ok()?;
            name.strip_suffix(".sreplay").map(str::to_owned)
        })
        .collect();
    names.sort_unstable();
    assert!(names.len() > 40, "the committed suite: {names:?}");
    let (mut failures, mut unrecorded, mut decoded_most) = (Vec::new(), Vec::new(), 0);
    for name in &names {
        let rendered = shipped_render(name);
        decoded_most = decoded_most.max(rendered.decoded_most);
        let Some(trail) = recorded.get(name) else {
            failures.push(format!("{name} has no recorded checksums on {ARCHITECTURE}"));
            unrecorded.push(name.as_str());
            continue;
        };
        if let Some(difference) = trail.first_difference(&rendered.trail) {
            failures.push(format!("{name}: {difference}"));
        } else if trail.ticks() != rendered.trail.ticks() {
            failures.push(format!("{name}: {} ticks, recorded {}", rendered.trail.ticks(), trail.ticks()));
        }
    }
    println!(
        "{} replays rendered, {} with no checksums on {ARCHITECTURE} ({unrecorded:?}); {decoded_most} bytes decoded \
         at most",
        names.len(),
        unrecorded.len()
    );
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    assert!(decoded_most <= DECODED_ROW_BYTES, "{decoded_most} bytes decoded, over Mobile-Low's row");
}

/// M6 U8b: the stems and lines the game streams read as they did decoded whole, to the bit: a session of the dodge
/// and its counter, the score's calm, the fight's music and the line ducking it, then the pause. And something
/// streams.
#[test]
fn streaming_moves_no_reading() {
    let streamed = SHIPPED.sounds.iter().filter(|(_, _, holding, _)| holding.streams()).count();
    assert!(streamed >= SHIPPED.score.1.sounds().count(), "{streamed} sounds stream: the stems at least");
    let heard = Heard::at(OutputProfile::Home, DynamicRange::Wide);
    let replay = FIGHTS[1];
    let as_shipped = render(replay, heard, true);
    let decoded = render(replay, Heard { decoded: true, ..heard }, true);
    let first = as_shipped.iter().zip(&decoded).position(|(a, b)| a.to_bits() != b.to_bits());
    assert_eq!(first, None, "{replay} streamed departs from decoded at a sample");
    assert_eq!(measure(&as_shipped, RATE), measure(&decoded, RATE));
}

/// Night narrows a session's loudness range by at least 6 LU from Wide's, at home: the calm before the longest
/// fight, the fight, and a pause after it. A fight alone, under its whole score, has little range to narrow.
#[test]
fn night_narrows_a_sessions_range() {
    let replay = FIGHTS[2];
    let wide = read(replay, Heard::at(OutputProfile::Home, DynamicRange::Wide), true);
    let night = read(replay, Heard::at(OutputProfile::Home, DynamicRange::Night), true);
    assert!(
        wide.range_lu - night.range_lu >= NIGHT_NARROWS_LU,
        "{replay}: Wide's range is {:.2} LU and Night's {:.2}",
        wide.range_lu,
        night.range_lu
    );
    assert!(night.true_peak_db <= f64::from(LIMITER_CEILING_DB), "{night:?}");
}

/// The player's overall volume moves the fight by exactly its decibels under every range that compresses, within
/// 0.5 LU: it's the mix's last gain, after the range and the limiter, so neither undoes the slider.
#[test]
fn the_volume_moves_the_fight_by_its_decibels() {
    let replay = FIGHTS[0];
    let mut misses = Vec::new();
    for range in [DynamicRange::Standard, DynamicRange::Night] {
        let full = read(replay, Heard::at(OutputProfile::Home, range), false).integrated_lufs;
        for volume in [0.5_f32, 0.2] {
            let heard = Heard { volume, ..Heard::at(OutputProfile::Home, range) };
            let moved = read(replay, heard, false).integrated_lufs - full;
            let wanted = 20.0 * f64::from(volume).log10();
            if (moved - wanted).abs() > 0.5 {
                misses.push(format!("{range:?} at {volume}: {moved:.2} LU, not {wanted:.2}"));
            }
        }
    }
    assert!(misses.is_empty(), "{}", misses.join("\n"));
}
