//! A voice language as an optional download, end to end (M6 U13b): an install of the cooked release without
//! `vo_ja` asks a host on this machine for it, fetches that group's packs alone, and the stage mounts them while it
//! runs. The conversation panel stays up through the Japanese greeting until Next. After deletion, the same
//! panel accompanies the English fallback. Each play checks the sound, mouth and offline mix.
//!
//! Like `opens_the_guide`, it supplies its own `main` (`harness = false`) and runs only when asked; it opens no
//! window and no audio device: `cargo xtask content`, then `cargo test -p game_app --test voice_packs -- --ignored`.

use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use ed25519_dalek::{Signer, SigningKey};
use game_combat::combat::{Combat, CombatOption};
use game_combat::dialogue::DialogueRunner;
use game_flow::update::{GroupState, PatchSetup, Patches};
use game_ui::dialogue::DialoguePanel;
use game_ui::menus::{
    DialogueModel, GameMenus, MenuCommand, MenuDocument, MenuScreen, MenuSetup, PlayerSettings,
};
use sapphire_assets::manifest::{self, Manifest, ManifestSignature};
use sapphire_assets::sound::Sound;
use sapphire_assets::{AssetId, AssetKind};
use sapphire_audio::LineKey;
use sapphire_core::frame_loads::{self, InPlay};
use sapphire_gameplay::DialogueId;
use sapphire_platform::{AppInitError, Host, Timestamp};
use sapphire_render::Renderer;
use sapphire_render::quality::QualitySettings;
use sapphire_rhi::{GpuContext, wgpu};
use sapphire_stage::audio::{CueSounds, OfflineAudio, ShowSounds, VoiceLoad};
use sapphire_stage::{Content, Stage, StageDesc, headless_gpu};
use sapphire_time::Stopwatch;
use sapphire_ui::Atlas;

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
/// The test key's seed (`sapphire_patch::TEST_KEY`'s), which the shipped and the hosted release are signed by.
const TEST_SEED: [u8; 32] = [0x50; 32];
const GROUP: &str = "vo_ja";
/// `content/vo/en.voice.ron`'s and `ja.voice.ron`'s sidecars.
const EN_LINES: AssetId = AssetId::from_text("2d8dee05-24de-455d-87e8-b9aec0658ed6");
const JA_LINES: AssetId = AssetId::from_text("f654779f-b76d-405b-92c8-588b3064b11d");
const LINE: &str = "guide_greet";
/// A frame's seconds.
const DT: f32 = 1.0 / 60.0;
/// The longest the fetch may take from a host on this machine.
const FETCH_LIMIT: Duration = Duration::from_secs(120);

fn main() -> ExitCode {
    if !std::env::args().any(|argument| argument == "--ignored") {
        eprintln!("voice_packs: needs a GPU and cooked content; run it with --ignored");
        return ExitCode::SUCCESS;
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let cook = root.join("target/content/desktop");
    if !cook.join(manifest::FILE_NAME).is_file() || !cook.join("vo_ja.spack").is_file() {
        eprintln!(
            "voice_packs: no desktop cook with vo_ja under target/content: cook it with `cargo xtask content`"
        );
        return ExitCode::FAILURE;
    }
    match run(&root, &cook) {
        Ok(()) => {
            eprintln!("voice_packs: ok");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("voice_packs: {error}");
            ExitCode::FAILURE
        }
    }
}

fn failed(error: impl std::fmt::Display) -> AppInitError {
    AppInitError::msg(error.to_string())
}

fn run(root: &Path, cook: &Path) -> Result<(), AppInitError> {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("voice_packs-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let result = lane(root, cook, &dir);
    let _ = fs::remove_dir_all(&dir);
    result
}

fn lane(root: &Path, cook: &Path, dir: &Path) -> Result<(), AppInitError> {
    // The cook's release, as version 1 signed by the test key: what the app shipped and what the host serves.
    let cooked =
        Manifest::read(&fs::read(cook.join(manifest::FILE_NAME)).map_err(failed)?).map_err(failed)?;
    let group = cooked.group(GROUP).ok_or_else(|| failed("the cook names no vo_ja group: cook it again"))?;
    assert!(cooked.group("vo_en").is_none(), "the base language's pack is required");
    let key = SigningKey::from_bytes(&TEST_SEED);
    let release = Manifest {
        version: 1,
        expires: u64::MAX,
        successor_keys: vec![key.verifying_key().to_bytes()],
        ..cooked.clone()
    };
    let body = release.body().map_err(failed)?;
    let signed = release
        .encode(&[ManifestSignature {
            key: key.verifying_key().to_bytes(),
            signature: key.sign(&body).to_bytes(),
        }])
        .map_err(failed)?;
    let group_packs: Vec<_> = release.group_packs(GROUP).cloned().collect();

    // The shipped content: every cooked file but vo_ja's packs, linked where it can be.
    let shipped = dir.join("shipped");
    fs::create_dir_all(&shipped).map_err(failed)?;
    for entry in fs::read_dir(cook).map_err(failed)? {
        let entry = entry.map_err(failed)?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let left_out = group_packs.iter().any(|pack| sapphire_assets::pack::file_name(&pack.name) == name);
        if left_out || name == manifest::FILE_NAME || !entry.file_type().map_err(failed)?.is_file() {
            continue;
        }
        let to = shipped.join(&name);
        if fs::hard_link(entry.path(), &to).is_err() {
            fs::copy(entry.path(), &to).map_err(failed)?;
        }
    }
    fs::write(shipped.join(manifest::FILE_NAME), &signed).map_err(failed)?;

    // The host: the release laid out as `xtask release` lays it, every pack at its header's hash.
    let mut files = BTreeMap::new();
    for pack in &release.packs {
        files.insert(
            sapphire_patch::pack_path(&pack.header_hash),
            cook.join(sapphire_assets::pack::file_name(&pack.name)),
        );
    }
    let host = FileHost::start(files, signed);
    let group_paths: Vec<String> =
        group_packs.iter().map(|pack| sapphire_patch::pack_path(&pack.header_hash)).collect();

    let setup = PatchSetup {
        dir: dir.join("patch"),
        host: Some(host.url()),
        root_keys: vec![sapphire_patch::TEST_KEY],
        app_build: u32::MAX,
    };
    let mut patches = Patches::open(&Host::with_content_at(&shipped), setup);
    let listed =
        patches.groups().into_iter().find(|listed| listed.name == GROUP).ok_or_else(|| failed("no group"))?;
    assert!(!listed.held && !listed.shipped, "the install is without vo_ja: {listed:?}");
    assert_eq!(listed.size, group.size, "its size is the manifest's");

    // The stage, the player having chosen Japanese: the base's pack mounts, and the chosen one's isn't there.
    let gpu = headless_gpu()?;
    let desc = StageDesc::new(patches.host(), &gpu, FORMAT, QualitySettings::default());
    let mut content = Content::new(patches.host(), desc.character, desc.sky)?;
    // The app says the base's until the install holds the chosen one's.
    content.set_voice_language(sapphire_stage::content::BASE_VOICE_LANGUAGE);
    let mut stage = Stage::new_with_content(gpu, desc, content)?;
    let sounds = ShowSounds {
        voices: vec![EN_LINES, JA_LINES],
        mix: Some(AssetId::from_text("9786340a-c6ae-4ffb-b3cb-8ec5220b9fb3")),
        ..ShowSounds::default()
    };
    let Stage { content, renderer, gpu, .. } = &mut stage;
    // The stand's read and decode, on this thread as a window's frame reads them (`DeviceOpening::begin` decodes on
    // the pool): the base's lines alone, as ja isn't held.
    let stand = Stopwatch::start();
    let mut audio = OfflineAudio::for_show(&sounds, content, renderer, gpu)?;
    let stand = stand.elapsed();
    assert_eq!(content.mounted_voice_languages(), ["en"], "the install doesn't hold ja");
    assert!(!audio.set_voice_language("ja"), "no Japanese lines yet");

    // Pressing its row fetches vo_ja's packs alone, and the stage mounts them while it runs.
    let mut fetch = patches.fetch_group(GROUP).ok_or_else(|| failed("the fetch didn't start"))?;
    let started = Stopwatch::start();
    let fetched = loop {
        match fetch.poll() {
            GroupState::Done(done) => break done.map_err(failed)?,
            GroupState::NewerFirst => return Err(failed("the host's release is the installed one")),
            state => {
                if started.elapsed() > FETCH_LIMIT {
                    return Err(failed(format!("still {state:?} after {FETCH_LIMIT:?}")));
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    };
    let served = host.served();
    let packs_sent: u64 =
        served.iter().filter(|(path, _)| *path != manifest::FILE_NAME).map(|(_, sent)| sent).sum();
    for (path, _) in &served {
        assert!(path == manifest::FILE_NAME || group_paths.contains(path), "asked for {path}, not vo_ja's");
    }
    assert!(
        packs_sent > 0 && packs_sent <= group.size,
        "fetched {packs_sent} of vo_ja's {} bytes",
        group.size
    );
    eprintln!(
        "voice_packs: fetched {packs_sent} bytes of vo_ja's {} ({} packs) in {:?}, {} received",
        group.size,
        group.packs,
        started.elapsed(),
        fetch.received()
    );
    assert!(patches.adopt(fetch), "the fetch's install is taken");
    assert!(patches.groups().iter().any(|listed| listed.name == GROUP && listed.held), "held once fetched");
    content.follow_content(&fetched);
    // The game's path: the pack mounts and the lines load through the asset server's asynchronous path, a frame
    // at a time, then decode on the warm-up pool; no frame waits on a read. With the audio pools' budgets at
    // nothing, anything unused is evicted at once, so a read after the residency let them go would read again.
    for kind in [AssetKind::Sound, AssetKind::Cue, AssetKind::VoiceLines] {
        content.set_resident_budget(kind, 0);
    }
    assert!(!content.is_resident(EN_LINES), "the stand let go of the base's table");
    let mut load =
        audio.begin_voice_language("ja", &sounds, content).ok_or_else(|| failed("nothing to load"))?;
    // Every frame of the join, not only after it: with the budgets at nothing, a table read and let go would be
    // gone by the end, so only a frame-by-frame look shows the base's table was never read for ja's.
    let (added, frames, longest) =
        until_added(&mut audio, &mut load, content, renderer, gpu, Some(EN_LINES))?;
    assert!(added?, "Japanese lines join the mixer");
    eprintln!(
        "voice_packs: the stand read and decoded the base's lines in {stand:?}; vo_ja's lines joined after \
         {frames} frames, the longest frame's share {longest:?}, no frame reading"
    );
    assert_eq!(content.mounted_voice_languages(), ["en", "ja"]);
    assert!(audio.set_voice_language("ja"));

    let ja_take = greet(root, cook, &mut stage, &mut audio, "ja", false)?;
    greet(root, cook, &mut stage, &mut audio, "ja", true)?;

    // The delete: the stage lets go first, then the files go, and the next line is the base's.
    let Stage { content, .. } = &mut stage;
    assert!(audio.remove_voice_language("ja", content)?, "the Japanese lines leave the mixer");
    assert_eq!(content.mounted_voice_languages(), ["en"]);
    // The game's delete: on its thread, polled a frame at a time, the install it ended on taken.
    let mut deleting = patches.start_delete(GROUP).ok_or_else(|| failed("the delete didn't start"))?;
    let started = Stopwatch::start();
    let removed = loop {
        if let Some(deleted) = patches.finish_delete(&mut deleting) {
            break deleted.map_err(failed)?;
        }
        if started.elapsed() > FETCH_LIMIT {
            return Err(failed(format!("the delete still runs after {FETCH_LIMIT:?}")));
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    content.follow_content(patches.host().content());
    assert_eq!(removed, group_packs.len(), "each of vo_ja's packs removed");
    for path in &group_paths {
        assert!(!dir.join("patch/installed").join(path).exists(), "{path} is gone");
    }
    assert!(
        patches.groups().iter().any(|listed| listed.name == GROUP && !listed.held),
        "not held once deleted"
    );
    let en_take = greet(root, cook, &mut stage, &mut audio, "en", false)?;
    // The pack is gone, so its lines can't be read again: an error, never read as a language not held.
    let Stage { content, renderer, gpu, .. } = &mut stage;
    let mut load =
        audio.begin_voice_language("ja", &sounds, content).ok_or_else(|| failed("nothing to load"))?;
    let (added, _, _) = until_added(&mut audio, &mut load, content, renderer, gpu, None)?;
    assert!(added.is_err(), "a deleted pack's mount is an error");
    eprintln!(
        "voice_packs: ja {ja_take:.2} s heard, deleted ({removed} packs), then en {en_take:.2} s from the base"
    );
    Ok(())
}

/// Moves `load` on a frame at a time, as the game does, until it's over: its outcome, how many frames it took and
/// the longest any frame spent on it. `never_read`, if given, must not be resident on any frame.
fn until_added(
    audio: &mut OfflineAudio,
    load: &mut VoiceLoad,
    content: &mut Content,
    renderer: &mut Renderer,
    gpu: &GpuContext,
    never_read: Option<AssetId>,
) -> Result<(Result<bool, AppInitError>, u32, Duration), AppInitError> {
    let started = Stopwatch::start();
    let (mut frames, mut longest) = (0, Duration::ZERO);
    // In play, as the game's frames are: a read done or waited for on this thread counts.
    let reads = frame_loads::loads().reads;
    let in_play = InPlay::begin();
    loop {
        content.update(renderer, gpu);
        if let Some(id) = never_read {
            assert!(!content.is_resident(id), "{id} was read on frame {frames}");
        }
        let frame = Stopwatch::start();
        let done = audio.finish_voice_language(load, content, renderer, gpu);
        longest = longest.max(frame.elapsed());
        frames += 1;
        if let Some(done) = done {
            drop(in_play);
            let read = frame_loads::loads().reads - reads;
            assert_eq!(read, 0, "a frame read {read} times for the lines");
            return Ok((done, frames, longest));
        }
        if started.elapsed() > FETCH_LIMIT {
            return Err(failed(format!("the lines still load after {FETCH_LIMIT:?}")));
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Play the actual conversation with Japanese text. The panel advances by command, independently
/// of the length of the selected voice and of the combat caption timer.
fn greet(
    root: &Path,
    cook: &Path,
    stage: &mut Stage,
    audio: &mut OfflineAudio,
    voice: &str,
    early: bool,
) -> Result<f32, AppInitError> {
    const GUIDE: AssetId = AssetId::from_text("7b3a0339-b2a1-4ac8-9cfa-458d4b0134a7");
    const SCREEN: MenuScreen = MenuScreen::DIALOGUE;
    const THRESHOLD: f32 = 0.00001;
    let sound = match voice {
        "ja" => AssetId::from_text("ac3761db-59af-4faa-9a6f-f72e6c7dd684"),
        "en" => AssetId::from_text("e7310479-f739-4644-a40b-df0045b33f19"),
        _ => return Err(failed("unexpected voice")),
    };
    let path = root.join(format!("content/vo/{voice}/{LINE}.ogg"));
    let take = Sound::from_vorbis(fs::read(path).map_err(failed)?).map_err(failed)?;
    let dry = take.decode().map_err(failed)?;
    assert_eq!(dry.channels, 1);
    let length = take.frames as f32 / take.sample_rate as f32;
    let signal = dry.samples.iter().rposition(|v| v.abs() > THRESHOLD).unwrap() + 1;
    let expected = signal as f32 / dry.sample_rate as f32;

    let Stage { content, renderer, gpu, .. } = stage;
    content.mount_pack("zone_lantern_ward")?;
    content.mount_pack("shared")?;
    let guide = content.load_dialogue(GUIDE, renderer, gpu)?;
    let screens =
        MenuDocument::read_with(&|path| fs::read(cook.join(path)).map_err(|error| error.to_string()))
            .map_err(failed)?;
    let assets = content.load_screens(&screens.ids(), renderer, gpu)?;
    let setup = MenuSetup {
        screens,
        settings: PlayerSettings { language: "ja".to_owned(), ..PlayerSettings::default() },
        bindings: sapphire_controls::default_bindings().map_err(failed)?,
        can_leave: true,
        can_mark: false,
        pseudo: false,
        version: String::new(),
    };
    let mut menus = GameMenus::new(assets, Atlas::paint(), setup).map_err(failed)?;
    menus.open_under(MenuScreen::HUD);
    let draw = |menus: &mut GameMenus, frame: u64| {
        menus.update(Timestamp::from_nanos(1_000_000_000 + frame * 16_666_667));
        assert_eq!(menus.take_commands().count(), 0);
        menus.draw((1280, 720), &mut Default::default());
    };
    for frame in 0..30 {
        draw(&mut menus, frame);
    }
    let mut combat = Combat::new(&CombatOption::Run {
        scenario: "dialogue-flag".to_owned(),
        start: Default::default(),
        script: None,
        keep: None,
    })
    .map_err(failed)?;
    let mut runner = DialogueRunner::new(vec![guide]);
    runner.bind(&combat);
    runner.open(DialogueId::from_raw(0), &mut combat).map_err(failed)?;
    let mut panel = DialoguePanel::default();
    let before = audio.stats().lines_in_base;
    let mut samples = Vec::new();
    let mut last_open = 0.0_f32;
    let frames = if early { 30 } else { 300 };
    for frame in 0..frames {
        panel.follow(&mut menus, &runner);
        draw(&mut menus, 30 + frame);
        assert!(panel.is_up() && menus.is_open(SCREEN));
        assert_eq!(menus.settings().language, "ja");
        assert_eq!(menus.model_mut::<DialogueModel>(SCREEN).unwrap().line, "dialogue-guide-greet");
        let tree = menus.tree(SCREEN).unwrap();
        let node = tree.find("line").unwrap();
        let rect = tree.screen_rect(node);
        assert!(
            tree.is_visible(node) && tree.opacity(node) > 0.0 && rect.width() > 0.0 && rect.height() > 0.0
        );
        let speech = runner.speech(false).expect("the greeting has a voice");
        assert_eq!(speech.line, LineKey::of(LINE));
        audio.update(DT, stage.scene.sound(), CueSounds { speech: Some(speech), ..CueSounds::NONE });
        assert!(audio.heard().lines.is_empty());
        audio.mix_with(DT, |block| samples.extend_from_slice(block));
        if let Some(heard) = audio.speaking() {
            assert_eq!(heard.sound, sound);
            let said = audio.said().expect("the take has a mouth curve");
            assert_eq!(said.serial, speech.serial);
            if said.mouth.open > 0.0 {
                last_open = heard.seconds;
            }
        }
    }
    assert_eq!(audio.stats().lines_in_base - before, u64::from(voice == "en"));
    assert_eq!(audio.stats().streams.underruns, 0);
    if early {
        assert!(audio.speaking().is_some());
    } else {
        assert!(last_open > length * 0.75, "{voice}: mouth last open at {last_open} s");
        let signal = samples
            .as_chunks::<2>()
            .0
            .iter()
            .rposition(|pair| pair.iter().any(|v| v.abs() > THRESHOLD))
            .unwrap()
            + 1;
        let heard = signal as f32 / 48_000.0 - audio.mix_latency().as_secs_f32();
        assert!((heard - expected).abs() < DT, "{voice}: last signal at {heard} s, source {expected} s");
    }
    assert!(panel.hear(MenuCommand::DialogueNext, &mut runner, &mut combat));
    panel.follow(&mut menus, &runner);
    draw(&mut menus, 30 + frames);
    assert_eq!(menus.model_mut::<DialogueModel>(SCREEN).unwrap().line, "dialogue-guide-ask");
    assert!(runner.speech(false).is_none());
    for _ in 0..15 {
        audio.update(DT, stage.scene.sound(), CueSounds::NONE);
        audio.mix(DT);
    }
    assert!(audio.speaking().is_none() && audio.said().is_none());
    audio.mix_with(DT, |block| assert!(block.iter().all(|v| v.abs() < THRESHOLD)));
    Ok(length)
}

/// A static host on this machine, serving the release's manifest and its packs from the cook's files, with `Range`
/// and kept-alive connections, counting the body bytes each path was sent.
struct FileHost {
    addr: SocketAddr,
    served: Arc<Mutex<Vec<(String, u64)>>>,
    stopped: Arc<AtomicBool>,
}

impl FileHost {
    fn start(files: BTreeMap<String, PathBuf>, manifest: Vec<u8>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
        let addr = listener.local_addr().expect("its address");
        let served = Arc::new(Mutex::new(Vec::new()));
        let stopped = Arc::new(AtomicBool::new(false));
        let (files, manifest) = (Arc::new(files), Arc::new(manifest));
        let (logged, stop) = (served.clone(), stopped.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                let Ok(stream) = stream else { continue };
                let (files, manifest, logged) = (files.clone(), manifest.clone(), logged.clone());
                std::thread::spawn(move || serve(stream, &files, &manifest, &logged));
            }
        });
        Self { addr, served, stopped }
    }

    fn url(&self) -> String {
        format!("http://127.0.0.1:{}/", self.addr.port())
    }

    fn served(&self) -> Vec<(String, u64)> {
        self.served.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

impl Drop for FileHost {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(self.addr);
    }
}

fn serve(
    mut stream: TcpStream,
    files: &BTreeMap<String, PathBuf>,
    manifest: &[u8],
    served: &Mutex<Vec<(String, u64)>>,
) {
    let mut pending = Vec::new();
    loop {
        let head = loop {
            if let Some(end) = pending.windows(4).position(|window| window == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&pending[..end]).into_owned();
                pending.drain(..end + 4);
                break head;
            }
            let mut chunk = [0; 1024];
            match stream.read(&mut chunk) {
                Ok(0) | Err(_) => return,
                Ok(read) => pending.extend_from_slice(&chunk[..read]),
            }
        };
        let mut lines = head.split("\r\n");
        let Some(path) = lines.next().and_then(|line| line.strip_prefix("GET /")?.split(' ').next()) else {
            return;
        };
        let path = path.to_owned();
        let range = lines.find_map(|line| {
            let (name, value) = line.split_once(':')?;
            let (start, end) = name
                .eq_ignore_ascii_case("range")
                .then_some(value)?
                .trim()
                .strip_prefix("bytes=")?
                .split_once('-')?;
            Some((start.parse::<u64>().ok()?, end.parse::<u64>().ok()? + 1))
        });
        let body = if path == manifest::FILE_NAME {
            Some(manifest.to_vec())
        } else {
            files.get(&path).and_then(|file| read(file, range).ok())
        };
        let Some(body) = body else {
            if stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n").is_err() {
                return;
            }
            continue;
        };
        let status =
            if range.is_some() && path != manifest::FILE_NAME { "206 Partial Content" } else { "200 OK" };
        let head = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\n\r\n", body.len());
        if stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(&body)).is_err() {
            return;
        }
        served.lock().unwrap_or_else(PoisonError::into_inner).push((path, body.len() as u64));
    }
}

/// The file's bytes in `range`, or all of them.
fn read(file: &Path, range: Option<(u64, u64)>) -> std::io::Result<Vec<u8>> {
    let mut file = fs::File::open(file)?;
    let len = file.metadata()?.len();
    let (start, end) = range.map_or((0, len), |(start, end)| (start, end.min(len)));
    let mut body = vec![0; end.saturating_sub(start) as usize];
    file.seek(SeekFrom::Start(start))?;
    file.read_exact(&mut body)?;
    Ok(body)
}
