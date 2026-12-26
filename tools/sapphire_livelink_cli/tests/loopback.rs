//! Live link over loopback TCP: a device half serving an asset server, a time-of-day timeline and
//! cvars, as an app does once a frame, and the desktop half's client pushing to it from another
//! thread; and tools of the tests' own, which send what the client doesn't (requests the app
//! never takes, requests that don't fit).

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

use sapphire_assets::material::{AnimeCharacterMaterial, Material};
use sapphire_assets::pack::{Codec, PackAsset, PackHeader, write_pack};
use sapphire_assets::texture::{Swizzle, Texture, TextureDesc, TextureFormat};
use sapphire_assets::{
    AssetBudgets, AssetChange, AssetId, AssetKind, AssetServer, AssetSlot, Handle, LoadError, LoadPriority,
    MemoryPackSource, PackFile, PackSource, ReadDone,
};
use sapphire_core::cvar::{AnyCvar, Cvar, CvarRegistry};
use sapphire_livelink::protocol::{
    AudioCounters, AudioReport, BusReport, Capture, DeviceStatus, GraphTrace, MAX_FRAME, Preamble, Reply,
    ReplyBody, Request, RequestBody, TerrainApplied, TerrainEdit, TileWrite, TileWrites, TracedParameter,
    VoiceReport, read_frame, write_frame,
};
use sapphire_livelink::{
    Client, LinkError, LinkMode, LiveLink, LivePacks, PROTOCOL_VERSION, Push, PushLimits, ReloadTracker,
    set_cvar,
};
use sapphire_time::Stopwatch;
use sapphire_world::tod::{TodTimeline, default_day};

const TEXTURE: AssetId = AssetId::from_bytes([1; 16]);
const MATERIAL: AssetId = AssetId::from_bytes([2; 16]);
const ZONE_TEXTURE: AssetId = AssetId::from_bytes([9; 16]);
/// The zone on stage here, whose terrain takes pushed strokes (M6 W14b).
const ZONE: AssetId = AssetId::from_bytes([10; 16]);
/// Its tiles' side, in samples.
const SIDE: u32 = 9;

static EXPOSURE: Cvar<f32> = Cvar::with_range("test.exposure", 0.0, -4.0, 4.0, "Exposure, in stops.");
/// A cvar a test has to itself: tests run at once, and this one reads what it leaves alone.
static LISTED: Cvar<f32> = Cvar::with_range("test.listed", 0.0, -4.0, 4.0, "A value to list.");

/// A cooked RGBA8 texture, `size` texels square, from `seed`: noise, so it doesn't compress.
fn texture(size: u32, seed: u32) -> Vec<u8> {
    let mut state = seed.wrapping_mul(0x9e37_79b9) | 1;
    let texels: Vec<u8> = (0..size * size * 4)
        .map(|_| {
            // xorshift32.
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as u8
        })
        .collect();
    let desc = TextureDesc {
        format: TextureFormat::Rgba8UnormSrgb,
        width: size,
        height: size,
        mip_level_count: 1,
        swizzle: Swizzle::IDENTITY,
    };
    Texture { desc, levels: vec![&texels] }.to_ktx2().unwrap()
}

/// A cooked anime character material of `base_color`, sampling [`TEXTURE`].
fn material(base_color: [f32; 4]) -> Vec<u8> {
    let document = AnimeCharacterMaterial {
        base_color,
        base_color_map: Some(TEXTURE),
        ..AnimeCharacterMaterial::default()
    };
    let swizzles = [Swizzle::IDENTITY; AnimeCharacterMaterial::TEXTURE_SLOTS.len()];
    Material::from_document(&document, &swizzles).unwrap().to_cooked().unwrap().into_vec()
}

fn packed(id: AssetId, kind: AssetKind, bytes: &[u8], dependencies: Vec<AssetId>) -> PackAsset {
    PackAsset::encode(id, kind, Codec::Lz4, bytes, dependencies, 3).unwrap()
}

/// The shared pack: the texture, and a material of `base_color` binding it.
fn shared(base_color: [f32; 4]) -> Vec<u8> {
    write_pack(vec![
        packed(TEXTURE, AssetKind::Texture, &texture(64, 1), Vec::new()),
        packed(MATERIAL, AssetKind::Material, &material(base_color), vec![TEXTURE]),
    ])
    .unwrap()
}

/// What a sandbox-like app holds: an asset server reading through live link's packs, what its
/// uploader received, a timeline and cvars.
struct App {
    server: AssetServer,
    packs: Arc<LivePacks>,
    link: LiveLink,
    tracker: ReloadTracker,
    /// Every upload: (asset, slot, generation) → its bytes.
    uploads: BTreeMap<(AssetId, u32), (AssetSlot, Vec<u8>)>,
    timeline: TodTimeline,
    /// The source of the one script a fight here runs, `boss.luau`.
    script: String,
    /// The one graph a character here plays, `character.animgraph.ron`: its parameter `speed` as overridden.
    speed: Option<f32>,
    cvars: CvarRegistry,
    frame: u64,
    /// The length of the PNG a capture answers with.
    capture_len: usize,
    /// [`ZONE`]'s terrain: a tile's bytes a cell, as pushed strokes leave them. What a renderer and a collision world
    /// make of them is the stage's (M6 W14b): here, only who they reach.
    terrain: BTreeMap<[i32; 2], Vec<u8>>,
}

impl App {
    fn new(base: MemoryPackSource) -> Self {
        Self::with_limits(base, PushLimits::DEFAULT)
    }

    /// An app whose pushed packs may hold at most `limits`.
    fn with_limits(base: MemoryPackSource, limits: PushLimits) -> Self {
        let packs = Arc::new(LivePacks::with_limits(base, limits));
        let mut server = AssetServer::new(packs.clone(), AssetBudgets::DESKTOP);
        server.mount_now("shared").unwrap();
        let link =
            LiveLink::start(LinkMode::Listen(SocketAddr::from(([127, 0, 0, 1], 0))), packs.clone()).unwrap();
        let mut cvars = CvarRegistry::new();
        cvars.register(&EXPOSURE).unwrap();
        cvars.register(&LISTED).unwrap();
        Self {
            server,
            packs,
            link,
            tracker: ReloadTracker::default(),
            uploads: BTreeMap::new(),
            timeline: default_day(),
            script: String::new(),
            speed: None,
            cvars,
            frame: 0,
            // As large as a phone's PNG gets.
            capture_len: 3 << 20,
            terrain: [[0, 0], [1, 0]].into_iter().map(|cell| (cell, vec![0; 256])).collect(),
        }
    }

    fn address(&self) -> SocketAddr {
        self.link.address()
    }

    /// One frame: loading and uploads, then what the link pushed, applied as the sandbox does.
    fn frame(&mut self) {
        self.frame += 1;
        self.server.update();
        let uploads = &mut self.uploads;
        self.server.upload(|upload| {
            uploads.insert((upload.id(), upload.generation()), (upload.slot(), upload.bytes().to_vec()));
            Ok(())
        });
        let changes = self.server.take_changes();
        self.tracker.record(&changes);
        self.tracker.settle(&self.server.stats());
        while let Some(push) = self.link.poll() {
            match push {
                Push::Status { reply } => reply.reply(ReplyBody::Status(DeviceStatus {
                    app: "loopback".into(),
                    cook: "desktop".into(),
                    frame: self.frame,
                    assets: self.server.stats().into(),
                    generations: self.tracker.generations().to_vec(),
                    ..DeviceStatus::default()
                })),
                Push::Cvar { name, value, reply } => reply.reply(set_cvar(&self.cvars, &name, &value)),
                Push::Cvars { reply } => reply.reply(sapphire_livelink::list_cvars(&self.cvars)),
                Push::Document { origin, type_name, text, reply } => {
                    if type_name != "sapphire::world::TodTimeline" {
                        reply.refuse(format!("{origin}: no owner for `{type_name}`"));
                        continue;
                    }
                    match TodTimeline::from_ron(&text) {
                        Ok(timeline) => {
                            self.timeline = timeline;
                            reply.reply(ReplyBody::DocumentApplied { owner: "the default day".into() });
                        }
                        Err(error) => reply.refuse(format!("{origin}: {error}")),
                    }
                }
                // What a fight does with it is the game's: here, only who it reaches.
                Push::Script { origin, source, reply } if origin == "boss.luau" => {
                    let changed = source != self.script;
                    self.script = source;
                    reply.reply(ReplyBody::ScriptApplied { changed });
                }
                Push::Script { origin, reply, .. } => reply.refuse(format!("{origin}: no fight runs it")),
                // What a graph does is the stage's: here, a trace that says what was set.
                Push::GraphTrace { graph, reply } if graph == "character.animgraph.ron" => {
                    reply.reply(ReplyBody::GraphTrace(GraphTrace {
                        graph,
                        characters: 1,
                        parameters: vec![TracedParameter {
                            name: "speed".into(),
                            value: self.speed.unwrap_or(0.0),
                            overridden: self.speed.is_some(),
                        }],
                        ..GraphTrace::default()
                    }));
                }
                Push::GraphOverride { graph, set, reply } if graph == "character.animgraph.ron" => {
                    match set {
                        Some((parameter, value)) if parameter == "speed" => {
                            self.speed = Some(value);
                            reply.reply(ReplyBody::GraphOverridden { characters: 1 });
                        }
                        Some((parameter, _)) => {
                            reply.refuse(format!("the graph has no parameter `{parameter}`"))
                        }
                        None => {
                            self.speed = None;
                            reply.reply(ReplyBody::GraphOverridden { characters: 1 });
                        }
                    }
                }
                Push::GraphTrace { graph, reply } | Push::GraphOverride { graph, reply, .. } => {
                    reply.refuse(format!("{graph}: no character plays it"));
                }
                Push::Shaders { reply, .. } => reply.refuse("no renderer here"),
                Push::Terrain { edit, reply } => match self.take_terrain(edit) {
                    Ok(applied) => reply.reply(ReplyBody::TerrainApplied(applied)),
                    Err(error) => reply.refuse(error),
                },
                Push::Pack { pack, reply } => match pack.apply(&self.packs, &mut self.server) {
                    Ok(outcome) => self.tracker.track(reply, outcome),
                    Err(error) => {
                        let message = error.to_string();
                        reply.refuse_pack(error, message);
                    }
                },
                // What a mixer would say (M6 U12b): here, its frame in the counters, and one voice.
                Push::Audio { reply } => reply.reply(ReplyBody::Audio(AudioReport {
                    playing: true,
                    device: "running".into(),
                    counters: AudioCounters {
                        voices: 1,
                        update_us: self.frame as u32,
                        ..AudioCounters::default()
                    },
                    buses: vec![BusReport { name: "sfx".into(), peak_db: Some(-6.0), rms_db: Some(-9.0) }],
                    snapshots: Vec::new(),
                    voices: vec![VoiceReport {
                        cue: MATERIAL,
                        sound: TEXTURE,
                        bus: "sfx".into(),
                        real: true,
                        priority: 128,
                        gain_db: -3.0,
                        occlusion: None,
                        following: false,
                    }],
                })),
                // A frame "drawn": its number in every byte.
                Push::Capture { reply } => reply.reply(ReplyBody::Captured(Capture {
                    frame: self.frame,
                    width: 2556,
                    height: 1179,
                    halved: 0,
                    png: vec![self.frame as u8; self.capture_len],
                })),
            }
        }
    }

    /// Lays a pushed frame of strokes on [`ZONE`]'s tiles, all or none: another zone, a cell it lacks or a tile of
    /// another side or a write past a tile is refused.
    fn take_terrain(&mut self, edit: TerrainEdit) -> Result<TerrainApplied, String> {
        if edit.zone != ZONE {
            return Err(format!("zone {} isn't the zone on stage", edit.zone));
        }
        if edit.side != SIDE {
            return Err(format!("tiles of {} samples a side aren't this game's {SIDE}", edit.side));
        }
        let mut terrain = self.terrain.clone();
        for tile in &edit.tiles {
            let bytes =
                terrain.get_mut(&tile.cell).ok_or(format!("the terrain has no cell {:?}", tile.cell))?;
            for write in &tile.writes {
                let at = write.at as usize;
                let place = bytes.get_mut(at..at + write.bytes.len()).ok_or("a write past its tile")?;
                place.copy_from_slice(&write.bytes);
            }
        }
        self.terrain = terrain;
        Ok(TerrainApplied { tiles: edit.tiles.len() as u32, colliders: 0 })
    }

    /// Runs frames until `client` (on another thread) is done, and returns its result.
    fn serve<T>(&mut self, client: JoinHandle<T>) -> T {
        for _ in 0..20_000 {
            if client.is_finished() {
                return client.join().unwrap();
            }
            self.frame();
            std::thread::sleep(Duration::from_millis(1));
        }
        panic!("the client didn't finish");
    }

    /// Loads `id` until it is uploaded.
    fn load(&mut self, id: AssetId) -> Handle<Material> {
        let handle = self.server.load_with(id, LoadPriority::Critical).unwrap();
        let uploads = &mut self.uploads;
        self.server
            .finish(&handle, |upload| {
                uploads.insert((upload.id(), upload.generation()), (upload.slot(), upload.bytes().to_vec()));
                Ok(())
            })
            .unwrap();
        handle
    }
}

fn on_client<T: Send + 'static>(
    address: SocketAddr,
    work: impl FnOnce(&mut Client) -> T + Send + 'static,
) -> JoinHandle<T> {
    std::thread::spawn(move || work(&mut Client::connect(address).unwrap()))
}

#[test]
fn a_pushed_material_change_reloads_behind_the_same_handle() {
    let base = MemoryPackSource::new();
    base.insert("shared", shared([1.0, 0.5, 0.5, 1.0]));
    let mut app = App::new(base);
    let handle = app.load(MATERIAL);
    assert_eq!(app.server.generation(&handle), 0);
    let (slot, _) = app.uploads[&(MATERIAL, 0)].clone();

    let edited = shared([0.2, 0.4, 1.0, 1.0]);
    let len = edited.len() as u64;
    let outcome =
        app.serve(on_client(app.address(), move |client| client.push_pack("shared", &edited).unwrap()));
    assert!(outcome.mounted);
    assert_eq!((outcome.changed, outcome.removed, outcome.reloading, outcome.len), (1, 0, 1, len));
    assert!(outcome.received < 1024, "the 16 KB texture stays on the device: sent {}", outcome.received);
    assert_eq!(outcome.reloaded.len(), 1, "{outcome:?}");
    let reloaded = outcome.reloaded[0];
    assert_eq!((reloaded.id, reloaded.kind, reloaded.generation), (MATERIAL, AssetKind::Material, 1));
    assert!(outcome.failed.is_empty());

    // The same handle, the same slot, the next generation, the new bytes.
    assert_eq!(app.server.generation(&handle), 1);
    let (new_slot, bytes) = &app.uploads[&(MATERIAL, 1)];
    assert_eq!(*new_slot, slot);
    assert_eq!(*bytes, material([0.2, 0.4, 1.0, 1.0]));
    assert!(!app.uploads.contains_key(&(TEXTURE, 1)), "the unchanged texture isn't sent again");

    // The status lists it; pushing the same pack again changes nothing and sends nothing.
    let status = app.serve(on_client(app.address(), |client| client.status().unwrap()));
    assert_eq!(status.generations, outcome.reloaded);
    let again = shared([0.2, 0.4, 1.0, 1.0]);
    let outcome =
        app.serve(on_client(app.address(), move |client| client.push_pack("shared", &again).unwrap()));
    assert_eq!((outcome.changed, outcome.reloading, outcome.received), (0, 0, 0));
    assert_eq!(app.server.generation(&handle), 1);
}

/// A push waits for everything still loading, so an asset it broke may be mended by the next push before it's answered:
/// the answer is what the asset came to, not that it kept its version.
#[test]
fn an_asset_mended_while_its_push_waits_is_not_listed_as_failed() {
    let base = MemoryPackSource::new();
    base.insert("shared", shared([1.0, 0.5, 0.5, 1.0]));
    let mut app = App::new(base);
    let handle = app.load(MATERIAL);
    let edited = shared([0.2, 0.4, 1.0, 1.0]);
    let client = on_client(app.address(), move |client| client.push_pack("shared", &edited).unwrap());
    let timer = Stopwatch::start();
    let (reply, outcome) = loop {
        match app.link.poll() {
            Some(Push::Pack { pack, reply }) => {
                break (reply, pack.apply(&app.packs, &mut app.server).unwrap());
            }
            Some(_) => panic!("only a pack was pushed"),
            None => std::thread::sleep(Duration::from_millis(1)),
        }
        assert!(timer.elapsed() < Duration::from_secs(20), "the pack never came");
    };
    app.tracker.track(reply, outcome);
    // The version before this one failed while the push waited, and this one is still to swap in.
    let error = LoadError::Stalled { id: MATERIAL };
    app.tracker.record(&[AssetChange::ReloadFailed { id: MATERIAL, kind: AssetKind::Material, error }]);
    let outcome = app.serve(client);
    assert_eq!(app.server.generation(&handle), 1);
    assert_eq!(outcome.reloaded.len(), 1, "{outcome:?}");
    assert!(outcome.failed.is_empty(), "{outcome:?}");
}

#[test]
fn a_capture_answers_with_the_frame_drawn_after_what_came_before_it() {
    let base = MemoryPackSource::new();
    base.insert("shared", shared([1.0; 4]));
    let mut app = App::new(base);
    let day = include_str!("../../../crates/sapphire_world/default_day.ron");
    let (applied_by, capture) = app.serve(on_client(app.address(), |client| {
        client.push_document("default_day.ron", day.to_owned()).unwrap();
        let applied_by = client.status().unwrap().frame;
        (applied_by, client.capture().unwrap())
    }));
    // The status came from the frame that applied the document or a later one, and the capture
    // from that frame or a later one still: the same frame when the request arrives while that
    // frame is still taking what came in (the sandbox draws after applying, so it shows).
    assert!(capture.frame >= applied_by, "captured in frame {}, before {applied_by}", capture.frame);
    assert_eq!((capture.width, capture.height, capture.halved), (2556, 1179, 0));
    assert_eq!(capture.png.len(), 3 << 20, "a reply of megabytes crosses whole");
    assert!(capture.png.iter().all(|&byte| byte == capture.frame as u8));
    let counters = app.link.counters();
    assert_eq!((counters.applied, counters.refused), (1, 0), "the document applied; a capture is a read");
}

#[test]
fn pushes_past_the_limits_are_refused_as_they_begin() {
    let base = MemoryPackSource::new();
    base.insert("shared", shared([1.0; 4]));
    let mut app = App::with_limits(base, PushLimits { packs: 1, ..PushLimits::DEFAULT });
    let zone = |seed| {
        write_pack(vec![packed(ZONE_TEXTURE, AssetKind::Texture, &texture(64, seed), Vec::new())]).unwrap()
    };
    let (first, second) = (zone(1), zone(2));
    let (errors, sent) = app.serve(on_client(app.address(), move |client| {
        let mut sent = client.push_pack("zone", &first).unwrap().received;
        // The one place is taken: another name, the app's own pack included, is refused before
        // any of it is sent, on a connection that goes on.
        let refused = [
            client.push_pack("zone2", &second).unwrap_err(),
            client.push_pack("shared", &second).unwrap_err(),
        ];
        sent += client.push_pack("zone", &second).unwrap().received;
        (refused, sent)
    }));
    for error in &errors {
        assert!(
            matches!(error, LinkError::Refused(message) if message.contains("1 pushed packs already")),
            "{error}"
        );
    }
    assert_eq!(app.packs.pushed().len(), 1);
    assert_eq!(app.link.counters().received, sent, "the refused pushes sent nothing");
}

/// A push under way on one connection holds what it reuses from the version it would replace, so
/// when another connection replaces that version those bytes stay on the budget until the first push
/// is done with them, here by its tool going away.
#[test]
fn a_push_under_way_keeps_what_it_reuses_on_the_budget() {
    let base = MemoryPackSource::new();
    base.insert("shared", shared([1.0; 4]));
    let zone = |size, seed| {
        write_pack(vec![packed(ZONE_TEXTURE, AssetKind::Texture, &texture(size, seed), Vec::new())]).unwrap()
    };
    let (big, tiny, other) = (zone(128, 1), zone(4, 2), zone(128, 3));
    let limits = PushLimits { resident: big.len() as u64 * 3 / 2, ..PushLimits::DEFAULT };
    let mut app = App::with_limits(base, limits);
    let address = app.address();
    let first = big.clone();
    app.serve(on_client(address, move |client| client.push_pack("zone", &first).unwrap()));

    let mut tool = RawTool::connect(address);
    let data = PackHeader::read(&big).unwrap().data_offset as usize;
    let begin =
        RequestBody::PackBegin { name: "zone".into(), len: big.len() as u64, head: big[..data].to_vec() };
    tool.send(1, begin);
    let reply = tool.reply().unwrap();
    assert!(
        matches!(&reply.body, ReplyBody::PackNeed { ranges } if ranges.is_empty()),
        "the same pack again asks for nothing: {reply:?}"
    );

    let retry = other.clone();
    let error = app.serve(on_client(address, move |client| {
        client.push_pack("zone", &tiny).unwrap();
        client.push_pack("zone2", &retry).unwrap_err()
    }));
    assert!(matches!(&error, LinkError::Refused(message) if message.contains("past the")), "{error}");
    assert!(app.packs.held() > big.len() as u64 / 2, "the push under way holds the big pack's bytes");

    // Its tool leaves, which drops the push, and the room comes back.
    drop(tool);
    let outcome = app.serve(on_client(address, move |client| {
        let mut attempts = 0;
        loop {
            match client.push_pack("zone2", &other) {
                Ok(outcome) => break outcome,
                Err(LinkError::Refused(message)) if attempts < 1000 && message.contains("past the") => {
                    attempts += 1;
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(error) => panic!("{error}"),
            }
        }
    }));
    assert!(outcome.received > 0);
    assert!(app.packs.held() <= limits.resident, "{} held", app.packs.held());
}

#[test]
fn a_pack_streams_in_chunks_and_serves_later_mounts() {
    let base = MemoryPackSource::new();
    base.insert("shared", shared([1.0; 4]));
    let mut app = App::new(base);
    // 1 MiB of noise: four chunks and more.
    let zone =
        write_pack(vec![packed(ZONE_TEXTURE, AssetKind::Texture, &texture(512, 7), Vec::new())]).unwrap();
    let len = zone.len() as u64;
    let outcome = app.serve(on_client(app.address(), move |client| client.push_pack("zone", &zone).unwrap()));
    assert!(!outcome.mounted, "the app hasn't mounted it");
    assert!(outcome.received > 4 * sapphire_livelink::protocol::CHUNK_LEN as u64 && outcome.received < len);
    assert_eq!(app.link.counters().received, outcome.received);

    // Mounting it later reads the pushed version.
    app.server.mount_now("zone").unwrap();
    let handle =
        app.server.load_with::<sapphire_assets::TextureAsset>(ZONE_TEXTURE, LoadPriority::Critical).unwrap();
    app.server.finish(&handle, |_| Ok(())).unwrap();
}

#[test]
fn one_default_push_moves_a_held_texture_in_either_direction_and_rejects_a_real_duplicate() {
    let root = std::env::temp_dir().join(format!("sapphire_link_move_{}", std::process::id()));
    let dir = root.join("desktop");
    std::fs::create_dir_all(&dir).unwrap();
    let pack = |anchor, moving: Option<u32>| {
        let mut entries = vec![packed(anchor, AssetKind::Texture, &texture(8, 1), vec![])];
        if let Some(seed) = moving {
            entries.push(packed(ZONE_TEXTURE, AssetKind::Texture, &texture(8, seed), vec![]));
        }
        write_pack(entries).unwrap()
    };
    let zone_anchor = AssetId::from_bytes([3; 16]);
    let base = MemoryPackSource::new();
    base.insert("shared", pack(TEXTURE, None));
    base.insert("zone", pack(zone_anchor, Some(2)));
    let mut app = App::new(base);
    app.server.mount_now("zone").unwrap();
    let handle =
        app.server.load_with::<sapphire_assets::TextureAsset>(ZONE_TEXTURE, LoadPriority::Critical).unwrap();
    app.server.finish(&handle, |_| Ok(())).unwrap();
    let push = |app: &mut App, shared, zone| {
        std::fs::write(dir.join("shared.spack"), pack(TEXTURE, shared)).unwrap();
        std::fs::write(dir.join("zone.spack"), pack(zone_anchor, zone)).unwrap();
        let address = app.address();
        let root = root.clone();
        app.serve(std::thread::spawn(move || {
            std::process::Command::new(env!("CARGO_BIN_EXE_sapphire_livelink"))
                .arg("--addr")
                .arg(address.to_string())
                .arg("--content")
                .arg(root)
                .arg("push")
                .output()
                .unwrap()
        }))
    };
    for (generation, shared, zone) in [(1, Some(3), None), (2, None, Some(4))] {
        let output = push(&mut app, shared, zone);
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        let bytes = texture(8, generation + 2);
        assert_eq!(app.server.generation(&handle), generation);
        assert_eq!(app.server.cooked_hash(ZONE_TEXTURE), Some(*blake3::hash(&bytes).as_bytes()));
        assert_eq!(app.uploads[&(ZONE_TEXTURE, generation)].1, bytes);
    }
    let refused = push(&mut app, Some(5), Some(4));
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("is in both pack"));
    assert_eq!(app.server.generation(&handle), 2);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_refused_pack_keeps_the_version_the_device_had() {
    let base = MemoryPackSource::new();
    base.insert("shared", shared([1.0; 4]));
    base.insert(
        "other",
        write_pack(vec![packed(ZONE_TEXTURE, AssetKind::Texture, &texture(8, 3), Vec::new())]).unwrap(),
    );
    let mut app = App::new(base);
    app.server.mount_now("other").unwrap();
    // `other` taking the shared pack's texture is refused by the server: the device goes on serving
    // the `other` it had.
    let clash = write_pack(vec![packed(TEXTURE, AssetKind::Texture, &texture(8, 3), Vec::new())]).unwrap();
    let error =
        app.serve(on_client(app.address(), move |client| client.push_pack("other", &clash).unwrap_err()));
    assert!(
        matches!(&error, LinkError::PackConflict { id, first, second } if *id == TEXTURE && first == "shared" && second == "other"),
        "{error}"
    );
    assert_eq!(app.link.counters().refused, 1);
    assert!(app.packs.pushed().is_empty(), "the refused version is served no more");
    assert!(app.server.contains(ZONE_TEXTURE));

    // A corrupt head is refused before anything is sent.
    let mut corrupt = shared([0.0; 4]);
    corrupt[300] ^= 0xff;
    let error =
        app.serve(on_client(app.address(), move |client| client.push_pack("shared", &corrupt).unwrap_err()));
    assert!(matches!(&error, LinkError::Refused(message) if message.contains("invalid")), "{error}");
}

#[test]
fn a_broken_document_is_refused_and_the_old_one_kept() {
    let mut app = App::new({
        let base = MemoryPackSource::new();
        base.insert("shared", shared([1.0; 4]));
        base
    });
    let day = include_str!("../../../crates/sapphire_world/default_day.ron");
    assert_eq!(app.timeline, default_day());

    // Data that doesn't fit the type: the envelope reads, the timeline doesn't.
    let wrong = day.replacen("time: 0.0", "time: \"midnight\"", 1);
    assert_ne!(wrong, day, "the default day starts at midnight");
    let error = app.serve(on_client(app.address(), move |client| {
        client.push_document("default_day.ron", wrong).unwrap_err()
    }));
    assert!(
        matches!(&error, LinkError::Refused(message) if message.starts_with("default_day.ron:")),
        "{error}"
    );
    assert_eq!(app.timeline, default_day(), "the old timeline is kept");

    // RON that doesn't parse at all is refused by the link itself.
    let unbalanced = day[..day.len() / 2].to_owned();
    let error = app.serve(on_client(app.address(), move |client| {
        client.push_document("default_day.ron", unbalanced).unwrap_err()
    }));
    assert!(matches!(error, LinkError::Refused(_)), "{error}");
    assert_eq!(app.timeline, default_day());

    // A valid edit replaces it.
    let edited = day.replacen("exposure: 0.7", "exposure: 0.9", 1);
    let expected = TodTimeline::from_ron(&edited).unwrap();
    assert_ne!(expected, default_day());
    let owner = app.serve(on_client(app.address(), move |client| {
        client.push_document("default_day.ron", edited).unwrap()
    }));
    assert_eq!(owner, "the default day");
    assert_eq!(app.timeline, expected);
}

#[test]
fn a_script_reaches_the_fight_running_it_by_its_file_name() {
    let mut app = App::new({
        let base = MemoryPackSource::new();
        base.insert("shared", shared([1.0; 4]));
        base
    });
    let source = "return { on_phase = function() sapphire.mark(1) end }";
    let (first, again, elsewhere) = app.serve(on_client(app.address(), move |client| {
        let first = client.push_script("boss.luau", source.to_owned()).unwrap();
        let again = client.push_script("boss.luau", source.to_owned()).unwrap();
        (first, again, client.push_script("other.luau", String::new()).unwrap_err())
    }));
    assert_eq!((first, again), (true, false), "the same source again changes nothing");
    assert!(
        matches!(&elsewhere, LinkError::Refused(message) if message.starts_with("other.luau:")),
        "{elsewhere}"
    );
    assert_eq!(app.script, source);
}

/// A frame of terrain strokes reaches the zone on stage, its runs landing in order, and a push for another zone or a
/// write its tile can't hold is refused whole (M6 W14b).
#[test]
fn a_terrain_edit_reaches_the_zone_on_stage_its_runs_in_order() {
    let mut app = App::new({
        let base = MemoryPackSource::new();
        base.insert("shared", shared([1.0; 4]));
        base
    });
    let run = |at: u32, bytes: &[u8]| TileWrite { at, bytes: bytes.to_vec() };
    let stroke = TerrainEdit {
        zone: ZONE,
        side: SIDE,
        tiles: vec![
            TileWrites { cell: [0, 0], writes: vec![run(64, &[1, 2, 3]), run(65, &[9])] },
            TileWrites { cell: [1, 0], writes: vec![run(100, &[7; 8])] },
        ],
    };
    let elsewhere = TerrainEdit { zone: TEXTURE, ..stroke.clone() };
    let halved = TerrainEdit { side: 5, ..stroke.clone() };
    let torn = TerrainEdit {
        zone: ZONE,
        side: SIDE,
        tiles: vec![
            TileWrites { cell: [0, 0], writes: vec![run(0, &[5])] },
            TileWrites { cell: [1, 0], writes: vec![run(250, &[5; 8])] },
        ],
    };
    let (applied, refused) = app.serve(on_client(app.address(), move |client| {
        let applied = client.push_terrain(stroke).unwrap();
        let refused =
            [elsewhere, halved, torn].map(|edit| client.push_terrain(edit).unwrap_err().to_string());
        (applied, refused)
    }));
    assert_eq!(applied, TerrainApplied { tiles: 2, colliders: 0 });
    assert_eq!(app.terrain[&[0, 0]][64..67], [1, 9, 3], "a later run lands over an earlier");
    assert_eq!(app.terrain[&[1, 0]][100..108], [7; 8]);
    assert!(refused[0].contains("isn't the zone on stage"), "{}", refused[0]);
    assert!(refused[1].contains("aren't this game's 9"), "{}", refused[1]);
    assert!(refused[2].contains("past its tile"), "{}", refused[2]);
    assert_eq!(app.terrain[&[0, 0]][0], 0, "a refused push lands none of its tiles");
}

/// A graph's trace and its overrides go by its file name, an override shows in the next trace, and a clear lets
/// it go (M6 A9).
#[test]
fn a_graphs_parameters_are_traced_and_overridden_by_its_file_name() {
    let mut app = App::new({
        let base = MemoryPackSource::new();
        base.insert("shared", shared([1.0; 4]));
        base
    });
    let graph = "character.animgraph.ron";
    let (before, took, during, refused, cleared, after, elsewhere) =
        app.serve(on_client(app.address(), move |client| {
            let before = client.graph_trace(graph).unwrap();
            let took = client.override_graph(graph, Some(("speed", 3.5))).unwrap();
            let during = client.graph_trace(graph).unwrap();
            let refused = client.override_graph(graph, Some(("height", 1.0))).unwrap_err();
            let cleared = client.override_graph(graph, None).unwrap();
            let after = client.graph_trace(graph).unwrap();
            (
                before,
                took,
                during,
                refused,
                cleared,
                after,
                client.graph_trace("slime.animgraph.ron").unwrap_err(),
            )
        }));
    let speed = |trace: &GraphTrace| (trace.parameters[0].value, trace.parameters[0].overridden);
    assert_eq!(speed(&before), (0.0, false));
    assert_eq!((took, cleared), (1, 1));
    assert_eq!(speed(&during), (3.5, true));
    assert!(matches!(&refused, LinkError::Refused(message) if message.contains("height")), "{refused}");
    assert_eq!(speed(&after), (0.0, false));
    assert!(matches!(&elsewhere, LinkError::Refused(message) if message.starts_with("slime")), "{elsewhere}");
}

/// A day that keys the world's emission (M1 W1's keyed emission), pushed as an artist edits the
/// default day: a new group in every key, carried like the others.
#[test]
fn a_pushed_day_keys_the_worlds_emission() {
    let mut app = App::new({
        let base = MemoryPackSource::new();
        base.insert("shared", shared([1.0; 4]));
        base
    });
    let day = include_str!("../../../crates/sapphire_world/default_day.ron");
    assert_eq!(app.timeline.evaluate(10.0).emission, 1.0, "the default day: as authored");
    // Lanterns a tenth as bright from sunrise to sunset, full from dusk to dawn.
    let mut keyed = day.to_owned();
    for (time, scale) in [("6.5", 0.1), ("10.0", 0.1), ("14.0", 0.1), ("17.5", 0.1), ("18.75", 0.1)]
        .into_iter()
        .chain([("0.0", 1.0), ("5.0", 1.0), ("20.0", 1.0)])
    {
        let key = format!("time: {time},");
        assert_eq!(keyed.matches(&key).count(), 1, "{key}");
        keyed = keyed.replacen(&key, &format!("{key} emission: {scale},"), 1);
    }
    let expected = TodTimeline::from_ron(&keyed).unwrap();
    let owner = app.serve(on_client(app.address(), move |client| {
        client.push_document("default_day.ron", keyed).unwrap()
    }));
    assert_eq!(owner, "the default day");
    assert_eq!(app.timeline, expected);
    assert_eq!(app.timeline.evaluate(10.0).emission, 0.1, "dim by day");
    assert_eq!(app.timeline.evaluate(22.0).emission, 1.0, "full at night");
    let sunset = app.timeline.evaluate(19.5).emission;
    assert!(sunset > 0.1 && sunset < 1.0, "coming on at dusk: {sunset}");
}

#[test]
fn cvars_are_set_by_name() {
    let mut app = App::new({
        let base = MemoryPackSource::new();
        base.insert("shared", shared([1.0; 4]));
        base
    });
    let (name, value) =
        app.serve(on_client(app.address(), |client| client.set_cvar("test.exposure", "1.5").unwrap()));
    assert_eq!((name.as_str(), value.as_str()), ("test.exposure", "1.5"));
    assert_eq!(EXPOSURE.get(), 1.5);

    let errors = app.serve(on_client(app.address(), |client| {
        [
            client.set_cvar("test.exposur", "1").unwrap_err(),
            client.set_cvar("test.exposure", "9").unwrap_err(),
        ]
    }));
    assert!(errors[0].to_string().contains("did you mean `test.exposure`"), "{}", errors[0]);
    assert!(errors[1].to_string().contains("within"), "{}", errors[1]);
    assert_eq!(EXPOSURE.get(), 1.5, "a refused value leaves the cvar as it was");
    EXPOSURE.reset();
    assert!(EXPOSURE.is_default());
}

/// A tool can list what a device has, with what it needs to draw each one, and sees what a set changed.
#[test]
fn cvars_are_listed_with_what_they_take() {
    let mut app = App::new({
        let base = MemoryPackSource::new();
        base.insert("shared", shared([1.0; 4]));
        base
    });
    let list = app.serve(on_client(app.address(), |client| client.cvars().unwrap()));
    let listed = list.iter().find(|cvar| cvar.name == "test.listed").expect("the cvar");
    assert_eq!(listed.kind, sapphire_livelink::protocol::CvarStatusKind::Float);
    assert_eq!(listed.value, LISTED.default_value().to_string());
    assert_eq!(listed.default, listed.value);
    assert!(listed.range.is_some());
    assert!(!listed.help.is_empty());
    assert!(list.windows(2).all(|pair| pair[0].name < pair[1].name), "in name order");

    let list = app.serve(on_client(app.address(), |client| {
        client.set_cvar("test.listed", "1.5").unwrap();
        client.cvars().unwrap()
    }));
    let listed = list.iter().find(|cvar| cvar.name == "test.listed").expect("the cvar");
    assert_eq!(listed.value, "1.5");
    LISTED.reset();
}

#[test]
fn other_protocol_versions_are_refused_on_both_sides() {
    let app = App::new({
        let base = MemoryPackSource::new();
        base.insert("shared", shared([1.0; 4]));
        base
    });
    // A tool of the next version: the device answers with its own preamble, then closes.
    let mut stream = TcpStream::connect(app.address()).unwrap();
    // Before the device closes it: macOS refuses socket options on a closed connection.
    stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    stream.write_all(&Preamble { version: PROTOCOL_VERSION + 1 }.to_bytes()).unwrap();
    let device = Preamble::read(&mut stream).unwrap();
    assert_eq!(device.version, PROTOCOL_VERSION);
    stream.write_all(&[0; 16]).ok();
    let mut rest = Vec::new();
    let _ = stream.read_to_end(&mut rest);
    assert!(rest.is_empty(), "nothing after the preamble");

    // A device of the next version: the tool says which versions met.
    let device = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = device.local_addr().unwrap();
    let fake = std::thread::spawn(move || {
        let (mut stream, _) = device.accept().unwrap();
        stream.write_all(&Preamble { version: PROTOCOL_VERSION + 1 }.to_bytes()).unwrap();
        let _ = Preamble::read(&mut stream);
    });
    let error = Client::connect(address).unwrap_err();
    assert!(
        matches!(error, LinkError::Version { peer, ours } if peer == PROTOCOL_VERSION + 1 && ours == PROTOCOL_VERSION),
        "{error}"
    );
    fake.join().unwrap();
}

/// A running app's audio comes back whole (M6 U12b), and a peer of the protocol before it, which can't ask for it,
/// is refused on both sides by the preamble before anything is sent. An ask is a read, never counted as applied.
#[test]
fn a_devices_audio_round_trips_and_a_peer_before_it_is_refused() {
    let mut app = App::new({
        let base = MemoryPackSource::new();
        base.insert("shared", shared([1.0; 4]));
        base
    });
    let (report, status) =
        app.serve(on_client(app.address(), |client| (client.audio().unwrap(), client.status().unwrap())));
    assert_eq!(status.applied, 0, "an ask is a read: it applies nothing");
    assert!(report.playing);
    assert_eq!(report.counters.voices, 1);
    assert!(report.counters.update_us > 0, "as of a frame the app ran");
    assert_eq!(report.buses, [BusReport { name: "sfx".into(), peak_db: Some(-6.0), rms_db: Some(-9.0) }]);
    assert_eq!((report.voices.len(), report.voices[0].cue), (1, MATERIAL));

    let before = PROTOCOL_VERSION - 1;
    let mut stream = TcpStream::connect(app.address()).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    stream.write_all(&Preamble { version: before }.to_bytes()).unwrap();
    assert_eq!(Preamble::read(&mut stream).unwrap().version, PROTOCOL_VERSION);
    let mut rest = Vec::new();
    let _ = stream.read_to_end(&mut rest);
    assert!(rest.is_empty(), "nothing after the preamble");

    let device = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = device.local_addr().unwrap();
    let fake = std::thread::spawn(move || {
        let (mut stream, _) = device.accept().unwrap();
        stream.write_all(&Preamble { version: before }.to_bytes()).unwrap();
        let _ = Preamble::read(&mut stream);
    });
    let error = Client::connect(address).unwrap_err();
    assert!(
        matches!(error, LinkError::Version { peer, ours } if peer == before && ours == PROTOCOL_VERSION),
        "{error}"
    );
    fake.join().unwrap();
}

#[test]
fn a_device_can_dial_the_tool() {
    // `adb reverse`: the tool listens, the device dials it.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let base = MemoryPackSource::new();
    base.insert("shared", shared([1.0; 4]));
    let packs = Arc::new(LivePacks::new(base));
    let link = LiveLink::start(LinkMode::Connect(address), packs).unwrap();
    let tool = std::thread::spawn(move || Client::accept(&listener).unwrap().status().unwrap());
    let status = loop {
        if tool.is_finished() {
            break tool.join().unwrap();
        }
        if let Some(Push::Status { reply }) = link.poll() {
            reply.reply(ReplyBody::Status(DeviceStatus { app: "dialed".into(), ..DeviceStatus::default() }));
        }
        std::thread::sleep(Duration::from_millis(1));
    };
    assert_eq!(status.app, "dialed");
    drop(link);
}

#[test]
fn a_dialing_device_waits_between_dials() {
    // Behind `adb reverse` with no tool on the desktop, adbd takes every dial and closes it at
    // once: the device must not spin, and must keep dialing.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap();
    let packs = Arc::new(LivePacks::new(MemoryPackSource::new()));
    let link = LiveLink::start(LinkMode::Connect(address), packs).unwrap();
    // The time from closing each dial to the next. The device waits once it sees the close, so
    // however late this thread takes a dial, the next can't come sooner than the wait.
    let (mut since_close, mut gaps) = (None::<Stopwatch>, Vec::new());
    let deadline = Stopwatch::start();
    while gaps.len() < 3 && deadline.elapsed() < Duration::from_secs(60) {
        match listener.accept() {
            Ok((stream, _)) => {
                gaps.extend(since_close.as_ref().map(Stopwatch::elapsed));
                drop(stream);
                since_close = Some(Stopwatch::start());
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(error) => panic!("{error}"),
        }
    }
    drop(link);
    assert_eq!(gaps.len(), 3, "the device dials again after each close, within a minute: {gaps:?}");
    assert!(
        gaps.iter().all(|gap| *gap >= Duration::from_millis(950)),
        "the device waits a second between dials: {gaps:?}"
    );
}

/// A tool of the test's own over a plain socket, which pipelines requests without waiting for
/// their replies and reads replies with a timeout, so a reply that never comes fails the test
/// rather than hanging it.
struct RawTool {
    stream: TcpStream,
}

impl RawTool {
    /// Connects to a device listening at `address`.
    fn connect(address: SocketAddr) -> Self {
        Self::handshake(TcpStream::connect(address).unwrap())
    }

    /// Takes the device that dials `listener`.
    fn accept(listener: &TcpListener) -> Self {
        Self::handshake(listener.accept().unwrap().0)
    }

    fn handshake(mut stream: TcpStream) -> Self {
        stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        stream.write_all(&Preamble::CURRENT.to_bytes()).unwrap();
        Preamble::read(&mut stream).unwrap().check().unwrap();
        Self { stream }
    }

    fn send(&mut self, id: u32, body: RequestBody) {
        write_frame(&mut self.stream, &Request { id, body }).unwrap();
    }

    fn reply(&mut self) -> Result<Reply, LinkError> {
        read_frame(&mut self.stream)
    }
}

/// Drops `link` on a thread of its own and says whether that finished within five seconds: a
/// link that can't close fails the test instead of hanging it (its thread is left behind).
fn closes_in_time(link: LiveLink) -> bool {
    let (closed, done) = mpsc::channel();
    std::thread::spawn(move || {
        drop(link);
        let _ = closed.send(());
    });
    done.recv_timeout(Duration::from_secs(5)).is_ok()
}

/// More requests than the link queues for the app (16), none of which the app takes.
const FLOOD: u32 = 32;

fn empty_packs() -> Arc<LivePacks> {
    Arc::new(LivePacks::new(MemoryPackSource::new()))
}

#[test]
fn a_dialing_link_closes_with_its_push_queue_full() {
    // A device behind `adb reverse` that stopped polling (in the background, or closing): the
    // dialing thread serves its connection itself, blocked handing the app a push while 16
    // wait, and closing the link joins that thread.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let link = LiveLink::start(LinkMode::Connect(listener.local_addr().unwrap()), empty_packs()).unwrap();
    let mut tool = RawTool::accept(&listener);
    for id in 0..FLOOD {
        tool.send(id, RequestBody::Status);
    }
    // The device reads the requests at once, and its reader blocks on the 17th.
    std::thread::sleep(Duration::from_millis(300));
    assert!(closes_in_time(link), "the link closes with pushes queued");
    // The requests the app never took go unanswered, and the connection closes.
    assert!(tool.reply().is_err());
}

#[test]
fn a_listening_link_closes_with_its_push_queue_full() {
    let link =
        LiveLink::start(LinkMode::Listen(SocketAddr::from(([127, 0, 0, 1], 0))), empty_packs()).unwrap();
    let mut tool = RawTool::connect(link.address());
    for id in 0..FLOOD {
        tool.send(id, RequestBody::Status);
    }
    std::thread::sleep(Duration::from_millis(300));
    assert!(closes_in_time(link), "the link closes with pushes queued");
    assert!(tool.reply().is_err());
}

#[test]
fn a_dialing_link_closes_while_its_tool_goes_too() {
    // The tool disconnects as the link closes, with the queue full.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let link = LiveLink::start(LinkMode::Connect(listener.local_addr().unwrap()), empty_packs()).unwrap();
    let mut tool = RawTool::accept(&listener);
    for id in 0..FLOOD {
        tool.send(id, RequestBody::Status);
    }
    std::thread::sleep(Duration::from_millis(300));
    let gone = std::thread::spawn(move || drop(tool));
    assert!(closes_in_time(link), "the link closes with pushes queued");
    gone.join().unwrap();
}

#[test]
fn a_dialing_link_closes_mid_handshake_and_while_idle() {
    // The tool took the dial and hasn't sent its preamble: the device waits for it unbounded.
    // Shutting the socket down ends that read on Unix, not on Windows: either way, closing the
    // link doesn't wait for it.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let link = LiveLink::start(LinkMode::Connect(listener.local_addr().unwrap()), empty_packs()).unwrap();
    let (silent, _) = listener.accept().unwrap();
    std::thread::sleep(Duration::from_millis(100));
    assert!(closes_in_time(link), "the link closes during a handshake");
    drop(silent);

    // Connected and idle: the device's reader waits for a request.
    let link = LiveLink::start(LinkMode::Connect(listener.local_addr().unwrap()), empty_packs()).unwrap();
    let mut tool = RawTool::accept(&listener);
    std::thread::sleep(Duration::from_millis(100));
    assert!(closes_in_time(link), "the link closes while a connection waits for requests");
    assert!(tool.reply().is_err(), "the tool sees the connection close");
}

/// The app's pack source, whose `open` waits until the test lets it go: a connection planning a
/// push waits in it as long as the test likes.
struct Gated {
    gate: Mutex<mpsc::Receiver<()>>,
    entered: mpsc::Sender<()>,
}

impl PackSource for Gated {
    fn open(&self, _: &str) -> std::io::Result<(PackFile, u64)> {
        self.entered.send(()).unwrap();
        // Until the test drops the sender.
        let _ = self.gate.lock().unwrap().recv();
        Err(std::io::ErrorKind::NotFound.into())
    }

    fn read(&self, _: PackFile, _: u64, _: usize, _: LoadPriority, done: ReadDone) {
        done(Err(std::io::ErrorKind::NotFound.into()));
    }
}

#[test]
fn a_dialing_link_closes_whatever_its_connection_waits_on() {
    // Closing a link waits for nothing its connection's thread waits on: a read that shutting
    // the socket down doesn't end (Windows doesn't end a pending `recv` so), or, here on every
    // OS, the app's pack source, which a connection planning a push reads.
    let (release, gate) = mpsc::channel::<()>();
    let (entered, arrived) = mpsc::channel();
    let packs = Arc::new(LivePacks::new(Gated { gate: Mutex::new(gate), entered }));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let link = LiveLink::start(LinkMode::Connect(listener.local_addr().unwrap()), packs).unwrap();
    let mut tool = RawTool::accept(&listener);
    let zone =
        write_pack(vec![packed(ZONE_TEXTURE, AssetKind::Texture, &texture(8, 3), Vec::new())]).unwrap();
    let head = zone[..PackHeader::read(&zone).unwrap().data_offset as usize].to_vec();
    tool.send(1, RequestBody::PackBegin { name: "zone".into(), len: zone.len() as u64, head });
    arrived.recv_timeout(Duration::from_secs(10)).expect("the connection entered the gated pack source");
    assert!(closes_in_time(link), "the link closes while its connection waits");
    // Let go, the connection ends unanswered: the link closed it.
    drop(release);
    assert!(tool.reply().is_err(), "the tool sees the connection close");
}

#[test]
fn overlong_names_are_refused_briefly_and_the_connection_goes_on() {
    let mut app = App::new({
        let base = MemoryPackSource::new();
        base.insert("shared", shared([1.0; 4]));
        base
    });
    let address = app.address();
    let day = include_str!("../../../crates/sapphire_world/default_day.ron");
    let replies = app.serve(std::thread::spawn(move || {
        let mut tool = RawTool::connect(address);
        // Nearly a frame's worth of name, in one well-framed request: refused unread.
        tool.send(1, RequestBody::SetCvar { name: "test.exposure".repeat(250_000), value: "1".into() });
        tool.send(2, RequestBody::SetCvar { name: "test.exposure".into(), value: "1".repeat(1 << 20) });
        tool.send(3, RequestBody::Document { origin: "day".repeat(1 << 20), text: day.to_owned() });
        // A name short enough to reach the app, which looks it up and quotes its start.
        tool.send(4, RequestBody::SetCvar { name: "q".repeat(1000), value: "1".into() });
        tool.send(5, RequestBody::Status);
        [tool.reply(), tool.reply(), tool.reply(), tool.reply(), tool.reply()]
    }));
    for (id, reply) in (1..=4).zip(&replies) {
        match reply {
            Ok(Reply { id: answered, body: ReplyBody::Error(message) }) if *answered == id => {
                assert!(message.len() < 200, "a short refusal, not the name again: {message}");
            }
            other => panic!("request {id}: {other:?}"),
        }
    }
    assert!(matches!(&replies[4], Ok(Reply { id: 5, body: ReplyBody::Status(_) })), "{:?}", replies[4]);
    assert_eq!(app.link.counters().refused, 4);
}

#[test]
fn a_reply_too_large_for_a_frame_is_refused_and_the_connection_goes_on() {
    let mut app = App::new({
        let base = MemoryPackSource::new();
        base.insert("shared", shared([1.0; 4]));
        base
    });
    // A capture the app failed to fit in a frame.
    app.capture_len = MAX_FRAME + 1;
    let address = app.address();
    let replies = app.serve(std::thread::spawn(move || {
        let mut tool = RawTool::connect(address);
        tool.send(1, RequestBody::Capture);
        tool.send(2, RequestBody::Status);
        [tool.reply(), tool.reply()]
    }));
    match &replies[0] {
        Ok(Reply { id: 1, body: ReplyBody::Error(message) }) => {
            assert!(message.contains("frame"), "{message}")
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(&replies[1], Ok(Reply { id: 2, body: ReplyBody::Status(_) })), "{:?}", replies[1]);
}
