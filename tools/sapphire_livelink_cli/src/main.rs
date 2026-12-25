//! The desktop half of live link (see `sapphire_livelink`): pushes to a development build and reads its
//! state. `cargo xtask link <command>` builds and runs it, passing `--content target/content`.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::net::{SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use anyhow::{Context as _, bail};
use sapphire_livelink::packs::PackMoves;
use sapphire_livelink::protocol::{DeviceStatus, MoveAttempt, PackOutcome, SourceFile, TickWindow};
use sapphire_livelink::{Client, DEFAULT_PORT, LinkError};
use sapphire_time::Stopwatch;
use sapphire_watch::{DEBOUNCE, FileWatcher, WatchId, sources};

const USAGE: &str = "\
Usage: sapphire_livelink [--addr <host:port> | --listen <host:port>] [--content <dir>] <command>

Talks to a development build's live link (spec §5.29): connects to it at --addr (default
127.0.0.1:7811), or with --listen waits for a device that dials (behind `adb reverse`).

Commands:
  status
      The device's app, platform and cook, its frame time, its assets, the generation of every
      asset replaced since it started, the packs it serves from pushes, the documents of a fight
      it takes as it runs and what its fighters are playing.
  cvar <name> <value>
      Set a cvar, as the dev console does.
  push [<file>...]
      Push packs (.spack, named by their stem: only the assets the device lacks are sent), RON
      documents (.ron: the device applies them by the type their envelope names), Luau scripts
      (.luau: the fight running a script of that file's name binds it between steps) and WGSL
      sources (.wgsl). With no files, push every pack of the device's cook in --content. Exits
      with an error if anything was refused, or an asset of a pack didn't reload. Check status
      for the documents a fight takes. A stock arena keeps its active moves and graphs fixed.
  capture <png>
      Write the next frame the device draws, with everything pushed before it, to <png>.
  watch [<document>...]
      Push what changes, until interrupted: the packs of the device's cook in --content when
      `cargo xtask content --cook <cook>` rewrites them (with --watch, on each saved source), the
      renderer's WGSL sources, the default day's timeline, the character light rig presets, the
      screen effect presets, the documents of a fight the device says it takes, its script among
      them, and the RON documents or Luau scripts named (a scene's own timeline, say).

Each command says how long the device took to answer, from the request to its reply. A device
has 10 s to answer (60 s for packs, shaders and captures), and must keep taking what is sent to
it; a request that fails so closes the connection, and may still apply on the device. push and
watch connect again for what comes after it.

Options:
  --addr <host:port>    The device to connect to.
  --listen <host:port>  Wait for the device to dial here instead.
  --content <dir>       Where cooked content is, a directory per cook (`target/content`).";

/// A script's source's extension.
const SCRIPT_SOURCE: &str = "luau";

/// How often `watch` collects what its watcher reported.
const POLL: Duration = Duration::from_millis(50);

fn main() -> ExitCode {
    match run(std::env::args().skip(1).collect()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: Vec<String>) -> anyhow::Result<()> {
    let mut target = Target::Connect(SocketAddr::from(([127, 0, 0, 1], DEFAULT_PORT)));
    let mut content = None;
    let mut rest = Vec::new();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let mut value = |name: &str| args.next().with_context(|| format!("{name} needs a value"));
        match arg.as_str() {
            "--addr" => target = Target::Connect(address(&value("--addr")?)?),
            "--listen" => target = Target::Listen(address(&value("--listen")?)?, None),
            "--content" => content = Some(PathBuf::from(value("--content")?)),
            "help" | "--help" | "-h" => {
                eprintln!("{USAGE}");
                return Ok(());
            }
            _ => rest.push(arg),
        }
    }
    let Some((command, rest)) = rest.split_first() else { bail!("no command given\n\n{USAGE}") };
    match (command.as_str(), rest) {
        ("status", []) => {
            let status = target.connect()?.status()?;
            print_status(&status);
            Ok(())
        }
        ("cvar", [name, value]) => {
            let mut client = target.connect()?;
            let stopwatch = Stopwatch::start();
            let (name, value) = client.set_cvar(name, value)?;
            eprintln!("{name} = {value}{}", took(&stopwatch));
            Ok(())
        }
        ("push", files) => push(&mut target, content.as_deref(), files),
        ("capture", [path]) => capture(&mut target, Path::new(path)),
        ("watch", documents) => {
            watch(&mut target, content.as_deref(), documents.iter().map(PathBuf::from).collect())
        }
        (command, rest) => bail!("unknown command or arguments: {command} {}\n\n{USAGE}", rest.join(" ")),
    }
}

fn address(text: &str) -> anyhow::Result<SocketAddr> {
    text.parse()
        .with_context(|| format!("`{text}` isn't an address and port, such as 127.0.0.1:{DEFAULT_PORT}"))
}

/// Where the device is.
enum Target {
    Connect(SocketAddr),
    /// Listening for the device to dial, once bound.
    Listen(SocketAddr, Option<TcpListener>),
}

/// A restart can interrupt the handshake or the initial status. Incompatible builds
/// need the version diagnostic instead of an endless wait for the same peer.
fn disconnected(error: &anyhow::Error) -> bool {
    matches!(
        error.downcast_ref::<LinkError>(),
        Some(LinkError::Closed | LinkError::Io(_) | LinkError::TimedOut(_) | LinkError::Stalled(_))
    )
}

impl Target {
    fn connect(&mut self) -> anyhow::Result<Client> {
        match self {
            Self::Connect(address) => Client::connect(*address).with_context(|| {
                format!(
                    "no live link at {address}: is a dev build running (`--features dev`), with its port forwarded \
                     on a phone?"
                )
            }),
            Self::Listen(address, listener) => {
                let listener = match listener {
                    Some(listener) => listener,
                    None => listener.insert(TcpListener::bind(*address).with_context(|| format!("can't listen at {address}"))?),
                };
                eprintln!("waiting for a device to dial {address}");
                // A device that dialed and went (an app restarted) left a connection in the backlog
                // that handshakes from its buffer and then reads as closed: take the next.
                loop {
                    let accepted = Client::accept(listener).and_then(|mut client| {
                        client.status()?;
                        Ok(client)
                    }).map_err(anyhow::Error::from);
                    match accepted {
                        Err(error) if disconnected(&error) => std::thread::sleep(POLL),
                        result => return result,
                    }
                }
            }
        }
    }

    /// Connects again after the connection closed, until it works.
    fn reconnect(&mut self) -> anyhow::Result<(Client, DeviceStatus)> {
        eprintln!("the connection closed; waiting for the device");
        loop {
            let connected = self.connect().and_then(|mut client| {
                let status = client.status()?;
                Ok((client, status))
            });
            match connected {
                Ok(pair) => {
                    eprintln!("connected again");
                    return Ok(pair);
                }
                Err(error) if disconnected(&error) => std::thread::sleep(Duration::from_secs(1)),
                Err(error) => return Err(error),
            }
        }
    }
}

/// Something to push.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Item {
    Pack(PathBuf),
    Document(PathBuf),
    Script(PathBuf),
    /// WGSL sources, pushed together.
    Shaders(Vec<PathBuf>),
}

impl Item {
    /// The files as items, by their extensions; WGSL files become one.
    fn from_files(files: Vec<PathBuf>) -> anyhow::Result<Vec<Self>> {
        let mut items = Vec::new();
        let mut shaders = Vec::new();
        for file in files {
            match file.extension().and_then(|extension| extension.to_str()) {
                Some(sapphire_assets::pack::PACK_EXTENSION) => items.push(Self::Pack(file)),
                Some("ron") => items.push(Self::Document(file)),
                Some(SCRIPT_SOURCE) => items.push(Self::Script(file)),
                Some("wgsl") => shaders.push(file),
                _ => bail!(
                    "{}: not a pack (.spack), document (.ron), script (.luau) or shader (.wgsl)",
                    file.display()
                ),
            }
        }
        if !shaders.is_empty() {
            items.push(Self::Shaders(shaders));
        }
        Ok(items)
    }

    /// A watched file, a document or a script by its extension.
    fn watched(path: &Path) -> Self {
        if path.extension().is_some_and(|extension| extension == SCRIPT_SOURCE) {
            Self::Script(path.to_owned())
        } else {
            Self::Document(path.to_owned())
        }
    }

    /// Pushes it, and says what the device did.
    fn push(
        &self,
        client: &mut Client,
        moves: &mut PackMoves<Item>,
        queue: &mut VecDeque<Item>,
    ) -> anyhow::Result<()> {
        match self {
            Self::Pack(path) => {
                moves.forget(self);
                let name = path
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .context("a pack's name is its file's stem")?;
                let bytes = std::fs::read(path).with_context(|| format!("can't read {}", path.display()))?;
                let stopwatch = Stopwatch::start();
                let outcome = match client.push_pack(name, &bytes) {
                    Err(error) => {
                        if let LinkError::PackConflict { first, .. } = &error
                            && moves.defer(first.clone(), self.clone())
                        {
                            eprintln!("{error}. Waiting for pack {first:?} to change.");
                            return Ok(());
                        }
                        return Err(error.into());
                    }
                    Ok(outcome) => outcome,
                };
                if outcome.mounted {
                    let (owner, _) = sapphire_assets::pack::pack_of_part(name);
                    queue.extend(moves.remounted(owner));
                }
                print_pack(name, &outcome, &stopwatch);
                // The push went through, but scripts read the exit code (review DV-7). `watch`
                // logs this and goes on, on a connection still open.
                if !outcome.failed.is_empty() {
                    bail!(
                        "pack {name}: {} assets didn't reload and kept their versions",
                        outcome.failed.len()
                    );
                }
            }
            Self::Document(path) => {
                let text = std::fs::read_to_string(path)
                    .with_context(|| format!("can't read {}", path.display()))?;
                let origin = file_name(path);
                let stopwatch = Stopwatch::start();
                let owner = client.push_document(&origin, text)?;
                eprintln!("{origin}: replaced the {owner}{}", took(&stopwatch));
            }
            Self::Script(path) => {
                let source = std::fs::read_to_string(path)
                    .with_context(|| format!("can't read {}", path.display()))?;
                let origin = file_name(path);
                let stopwatch = Stopwatch::start();
                let changed = client.push_script(&origin, source)?;
                let what = if changed { "the fight runs it from the next step" } else { "no change" };
                eprintln!("{origin}: {what}{}", took(&stopwatch));
            }
            Self::Shaders(paths) => {
                let files = paths
                    .iter()
                    .map(|path| {
                        let text = std::fs::read_to_string(path)
                            .with_context(|| format!("can't read {}", path.display()))?;
                        Ok(SourceFile { name: file_name(path), text })
                    })
                    .collect::<anyhow::Result<Vec<_>>>()?;
                let names: Vec<String> = files.iter().map(|file| file.name.clone()).collect();
                let stopwatch = Stopwatch::start();
                // Answered once the new pipelines show: the time taken is the time to visible.
                let (programs, pipelines, frames) = client.push_shaders(files)?;
                eprintln!(
                    "{}: {programs} programs and {pipelines} pipelines rebuilt while {frames} frames drew{}",
                    names.join(", "),
                    took(&stopwatch)
                );
            }
        }
        Ok(())
    }
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned())
}

/// How long since `stopwatch` started, from a request to its reply, for messages.
fn took(stopwatch: &Stopwatch) -> String {
    format!(" (in {:.1} ms)", stopwatch.elapsed().as_secs_f64() * 1000.0)
}

/// `capture`: the device's next frame, written to `path`.
fn capture(target: &mut Target, path: &Path) -> anyhow::Result<()> {
    let mut client = target.connect()?;
    let stopwatch = Stopwatch::start();
    let capture = client.capture()?;
    let elapsed = took(&stopwatch);
    std::fs::write(path, &capture.png).with_context(|| format!("can't write {}", path.display()))?;
    let halved = match capture.halved {
        0 => String::new(),
        times => format!(", halved {times} times to fit a frame"),
    };
    eprintln!(
        "frame {} ({}x{}{halved}) written to {}{elapsed}",
        capture.frame,
        capture.width,
        capture.height,
        path.display()
    );
    Ok(())
}

/// `push`: the files given, or every pack of the device's cook.
fn push(target: &mut Target, content: Option<&Path>, files: &[String]) -> anyhow::Result<()> {
    let mut client = target.connect()?;
    let files = if files.is_empty() {
        let content = content.context("give files to push, or --content to push the device's cook")?;
        let status = client.status()?;
        let dir = content.join(&status.cook);
        let packs = packs_in(&dir)?;
        if packs.is_empty() {
            bail!(
                "no packs in {}: cook them with `cargo xtask content --cook {}`",
                dir.display(),
                status.cook
            );
        }
        packs
    } else {
        files.iter().map(PathBuf::from).collect()
    };
    let mut failed = 0;
    let mut moves = PackMoves::default();
    let mut items = VecDeque::from(Item::from_files(files)?);
    while let Some(item) = items.pop_front() {
        // A push that failed on the connection closed it: the next one connects again.
        if client.is_closed() {
            eprintln!("connecting again");
            client = target.connect()?;
        }
        if let Err(error) = item.push(&mut client, &mut moves, &mut items) {
            eprintln!("error: {error:#}");
            failed += 1;
        }
    }
    failed += moves.drain().count();
    if failed > 0 {
        bail!("{failed} of the pushes failed; the device kept what it had for what failed");
    }
    Ok(())
}

/// The packs in `dir`, by name.
fn packs_in(dir: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let mut packs = Vec::new();
    for entry in std::fs::read_dir(dir).with_context(|| format!("can't read {}", dir.display()))? {
        let path = entry?.path();
        if path.extension().is_some_and(|extension| extension == sapphire_assets::pack::PACK_EXTENSION) {
            packs.push(path);
        }
    }
    packs.sort();
    Ok(packs)
}

/// Each file of `paths` once, however its path is spelled: one named twice would be pushed twice per
/// save, which the device counts as two edits. A path that doesn't resolve stands for itself.
fn each_once(paths: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
    let mut seen = Vec::new();
    let mut once = Vec::new();
    for path in paths {
        let file = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        if !seen.contains(&file) {
            seen.push(file);
            once.push(path);
        }
    }
    once
}

fn accepted_shader(name: &Path, accepted: &[String]) -> bool {
    name.extension().is_some_and(|ext| ext == "wgsl")
        && name.to_str().is_some_and(|name| accepted.iter().any(|file| file == name))
}

/// Push every accepted local shader together, so a device that restarted gets them all.
/// Device names are filters on local entries, never paths to read.
fn shader_batch(dir: &Path, accepted: &[String]) -> anyhow::Result<Item> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        if accepted_shader(Path::new(&entry.file_name()), accepted) {
            files.push(entry.path());
        }
    }
    files.sort();
    Ok(Item::Shaders(files))
}

/// A save may move the directory away while we enumerate it. Keep document and
/// pack pushes moving and try the whole batch again after a delay.
fn queue_shaders(dir: &Path, accepted: &[String], items: &mut VecDeque<Item>) -> Option<Stopwatch> {
    items.retain(|item| !matches!(item, Item::Shaders(_)));
    if accepted.is_empty() {
        return None;
    }
    match shader_batch(dir, accepted) {
        Ok(batch) => {
            items.push_back(batch);
            None
        }
        Err(error) => {
            eprintln!("scanning {}: {error:#}. Retrying shaders.", dir.display());
            Some(Stopwatch::start())
        }
    }
}

/// The current session chooses which changes become pushes. Keep the watcher itself alive
/// across reconnects: it reuses directory IDs and keeps saves queued while we wait for a peer.
struct Subscriptions {
    packs: Option<(WatchId, PathBuf)>,
    documents: Vec<(WatchId, OsString, PathBuf)>,
    shader_files: Vec<String>,
}

impl Subscriptions {
    fn install(
        watcher: &mut FileWatcher,
        content: Option<&Path>,
        extra: &[PathBuf],
        status: &DeviceStatus,
    ) -> anyhow::Result<Self> {
        let packs = match content {
            Some(content) => {
                let dir = content.join(&status.cook);
                std::fs::create_dir_all(&dir)?;
                eprintln!(
                    "watching {} (cook it with `cargo xtask content --cook {}`)",
                    dir.display(),
                    status.cook
                );
                Some((watcher.watch(&dir)?, dir))
            }
            None => {
                eprintln!("not watching packs: no --content");
                None
            }
        };
        let mut documents: Vec<(WatchId, OsString, PathBuf)> = Vec::new();
        let engine =
            [sources::default_day(), sources::default_light_rigs(), sources::default_screen_effects()];
        let fight = status.documents.iter().map(|document| sources::repository_file(&document.source));
        for path in each_once(engine.into_iter().chain(extra.iter().cloned()).chain(fight)) {
            let dir = path.parent().filter(|dir| !dir.as_os_str().is_empty()).unwrap_or(Path::new("."));
            let name = path.file_name().context("a document is a file")?.to_owned();
            documents.push((watcher.watch(dir)?, name, path.clone()));
            eprintln!("watching {}", path.display());
        }
        Ok(Self { packs, documents, shader_files: status.shader_files.clone() })
    }

    /// Discard pending saves for inputs the new app doesn't take. Pick up new inputs saved
    /// during the disconnect before their directories were watched.
    fn reconcile(&self, previous: &Self, items: &mut VecDeque<Item>, since: u64) -> anyhow::Result<bool> {
        let changed = |path: &Path| {
            path.metadata()
                .and_then(|meta| meta.modified())
                .ok()
                .and_then(|mtime| mtime.duration_since(std::time::UNIX_EPOCH).ok())
                .is_some_and(|mtime| mtime.as_secs() >= since)
        };
        let mut shaders = false;
        items.retain(|item| match item {
            Item::Pack(path) => {
                self.packs.as_ref().is_some_and(|(_, dir)| path.parent() == Some(dir.as_path()))
            }
            Item::Document(path) | Item::Script(path) => {
                self.documents.iter().any(|(_, _, active)| active == path)
            }
            Item::Shaders(_) => {
                shaders = true;
                false
            }
        });
        for doc in &self.documents {
            if !previous.documents.contains(doc) && changed(&doc.2) {
                items.push_back(Item::watched(&doc.2));
            }
        }
        if self.packs != previous.packs
            && let Some((_, dir)) = &self.packs
        {
            items.extend(packs_in(dir)?.into_iter().filter(|path| changed(path)).map(Item::Pack));
        }
        Ok(shaders)
    }
}

/// The push that closed the connection. It gets one more try on the next connection, then waits for
/// another save, so an edit that takes the app down doesn't take it down again at every restart.
#[derive(Default)]
struct Retry(Option<Item>);

impl Retry {
    /// Forgets a push the new session doesn't take. `reconcile` drops a shader batch to build it again,
    /// so `shaders` says whether one is still to come.
    fn keep(&mut self, items: &VecDeque<Item>, shaders: bool) {
        self.0.take_if(|item| match item {
            Item::Shaders(_) => !shaders,
            _ => !items.contains(item),
        });
    }

    /// Whether `item` is that push, whose one more try this is.
    fn is(&mut self, item: &Item) -> bool {
        self.0
            .take_if(|tried| matches!((&*tried, item), (Item::Shaders(_), Item::Shaders(_))) || tried == item)
            .is_some()
    }
}

/// `watch`: pushes what changes, `extra` documents among it, reconnecting when the device goes
/// away.
fn watch(target: &mut Target, content: Option<&Path>, extra: Vec<PathBuf>) -> anyhow::Result<()> {
    for document in &extra {
        let watchable =
            document.extension().is_some_and(|extension| extension == "ron" || extension == SCRIPT_SOURCE);
        if !watchable || !document.is_file() {
            bail!("{}: not a RON document or a Luau script to watch", document.display());
        }
    }
    let mut client = target.connect()?;
    let status = client.status()?;
    print_status(&status);
    let mut watcher = FileWatcher::new(DEBOUNCE)?;
    let shader_dir = sources::shader_dir();
    let shaders = watcher.watch(&shader_dir)?;
    eprintln!("watching {}", shader_dir.display());
    let mut active = Subscriptions::install(&mut watcher, content, &extra, &status)?;
    let mut heartbeat = Stopwatch::start();
    let mut moves = PackMoves::default();
    let mut items = VecDeque::new();
    let mut since = sapphire_time::calendar_seconds();
    let mut retry = Retry::default();
    let mut shader_retry: Option<Stopwatch> = None;
    loop {
        let mut shaders_changed =
            shader_retry.as_ref().is_some_and(|timer| timer.elapsed() >= Duration::from_secs(1));
        // Notice a restart even when the next edit belongs only to the replacement app.
        if !client.is_closed() && heartbeat.elapsed() >= Duration::from_secs(1) {
            if client.status().is_ok() {
                since = sapphire_time::calendar_seconds();
            }
            heartbeat = Stopwatch::start();
        }
        if client.is_closed() {
            let (connected, status) = target.reconnect()?;
            client = connected;
            print_status(&status);
            let next = Subscriptions::install(&mut watcher, content, &extra, &status)?;
            items.extend(moves.drain());
            shaders_changed |= next.reconcile(&active, &mut items, since)?;
            retry.keep(&items, shaders_changed && !next.shader_files.is_empty());
            watcher.retain(|id| {
                id == shaders
                    || next.packs.as_ref().is_some_and(|(watch, _)| *watch == id)
                    || next.documents.iter().any(|(watch, _, _)| *watch == id)
            });
            active = next;
            since = sapphire_time::calendar_seconds();
            heartbeat = Stopwatch::start();
        }
        let pending = items.len();
        let events = watcher.poll();
        for error in events.errors {
            eprintln!("watching: {error}");
        }
        for changed in events.changed {
            let name = Path::new(&changed.name);
            let extension = name.extension().and_then(|extension| extension.to_str());
            if let Some((watch, dir)) = &active.packs
                && *watch == changed.watch
                && extension == Some(sapphire_assets::pack::PACK_EXTENSION)
            {
                let path = dir.join(name);
                // A pack removed, or the temporary name it was written under, is no push.
                if path.is_file() {
                    let item = Item::Pack(path);
                    if !items.iter().take(pending).any(|queued| queued == &item) {
                        items.push_back(item);
                    }
                }
            }
            if changed.watch == shaders && accepted_shader(name, &active.shader_files) {
                shaders_changed = true;
            }
            for (watch, file, path) in &active.documents {
                if *watch == changed.watch && *file == changed.name {
                    let item = Item::watched(path);
                    if !items.iter().take(pending).any(|queued| queued == &item) {
                        items.push_back(item);
                    }
                }
            }
        }
        if shaders_changed {
            shader_retry = queue_shaders(&shader_dir, &active.shader_files, &mut items);
        }
        while let Some(item) = items.pop_front() {
            let retried = retry.is(&item);
            if let Err(error) = item.push(&mut client, &mut moves, &mut items) {
                eprintln!("error: {error:#}");
                if matches!(item, Item::Shaders(_)) && error.is::<std::io::Error>() {
                    shader_retry = Some(Stopwatch::start());
                }
                if client.is_closed() {
                    // The next pass checks the whole queue against the new session before retrying.
                    if !retried {
                        retry = Retry(Some(item.clone()));
                        items.push_front(item);
                    }
                    break;
                }
            }
        }
        std::thread::sleep(POLL);
    }
}

fn print_status(status: &DeviceStatus) {
    eprintln!("{} on {}, reading the {} cook", status.app, status.platform, status.cook);
    eprintln!("frame {}, {:.2} ms", status.frame, f64::from(status.frame_time_us) / 1000.0);
    if status.stock_inputs_locked {
        eprintln!("stock arena locks the shared pack, active moves and fighter graphs");
    }
    let assets = &status.assets;
    eprintln!(
        "assets: {} ({} ready, {} loading, {} failed), {} reloading; {} reloads, {} failed",
        assets.assets,
        assets.ready,
        assets.loading,
        assets.failed,
        assets.reloading,
        assets.reloads,
        assets.reload_failures
    );
    eprintln!(
        "live link: {} applied, {} refused, {} received",
        status.applied,
        status.refused,
        size(status.received)
    );
    for asset in &status.generations {
        eprintln!("  {} {} is generation {}", asset.kind, asset.id, asset.generation);
    }
    for pack in &status.pushed_packs {
        eprintln!(
            "pack {} is served from a push ({}): a cook of it changes nothing until a restart",
            pack.name,
            size(pack.len)
        );
    }
    for document in &status.documents {
        eprintln!("{} ({}): {} edits", document.source, document.owner, document.edits);
    }
    for attempt in &status.attempts {
        eprintln!("{}", attempt_line(attempt));
    }
}

/// What a fighter is playing, for people.
fn attempt_line(attempt: &MoveAttempt) -> String {
    let windows = |windows: &[TickWindow]| {
        let spans: Vec<String> = windows.iter().map(|span| format!("{}..{}", span.from, span.to)).collect();
        spans.join(", ")
    };
    format!(
        "actor {} plays {} (playing {}, revision {} of {}): {}+{}+{} ticks, hits at {}, cancels at {}",
        attempt.actor,
        attempt.name,
        attempt.serial,
        attempt.revision,
        attempt.newest_revision,
        attempt.startup,
        attempt.active,
        attempt.recovery,
        windows(&attempt.hit_windows),
        windows(&attempt.cancel_windows),
    )
}

fn print_pack(name: &str, outcome: &PackOutcome, stopwatch: &Stopwatch) {
    let applied = if outcome.mounted {
        format!("{} changed, {} removed, {} reloading", outcome.changed, outcome.removed, outcome.reloading)
    } else {
        "not mounted by the app; served to whatever mounts it".to_owned()
    };
    eprintln!(
        "pack {name}: sent {} of {}; {applied}{}",
        size(outcome.received),
        size(outcome.len),
        took(stopwatch)
    );
    for asset in &outcome.reloaded {
        eprintln!("  {} {} is now generation {}", asset.kind, asset.id, asset.generation);
    }
    for asset in &outcome.failed {
        eprintln!("  {} {} kept its version: {}", asset.kind, asset.id, asset.error);
    }
}

/// `bytes` for people.
fn size(bytes: u64) -> String {
    match bytes {
        0..1_000 => format!("{bytes} B"),
        1_000..1_000_000 => format!("{:.1} KB", bytes as f64 / 1e3),
        _ => format!("{:.1} MB", bytes as f64 / 1e6),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use sapphire_assets::pack::{Codec, PackAsset, write_pack};
    use sapphire_assets::{AssetId, AssetKind, MemoryPackSource};
    use sapphire_livelink::protocol::{AssetFailure, ReplyBody};
    use sapphire_livelink::{LinkMode, LiveLink, LivePacks, Push};

    use super::*;

    #[test]
    fn watch_retries_a_dropped_handshake_but_reports_both_versions() {
        use sapphire_livelink::protocol::Preamble;
        use std::io::Write as _;
        use std::net::TcpStream;

        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let mut target = Target::Listen(address, Some(listener));
        let ours = Preamble::CURRENT.version;
        let peer = ours + 1;
        let device = std::thread::spawn(move || {
            drop(TcpStream::connect(address).unwrap());
            let mut stream = TcpStream::connect(address).unwrap();
            stream.write_all(&Preamble { version: peer }.to_bytes()).unwrap();
            let _ = Preamble::read(&mut stream);
        });
        let error = target.reconnect().unwrap_err();
        assert!(
            matches!(error.downcast_ref::<LinkError>(), Some(LinkError::Version { peer: p, ours: o }) if (*p, *o) == (peer, ours))
        );
        device.join().unwrap();
    }

    /// A pack of one asset in a file of its own under the system's temporary directory.
    fn pack_file(name: &str) -> PathBuf {
        let id = AssetId::from_bytes([1; 16]);
        let asset = PackAsset::encode(id, AssetKind::Rig, Codec::Lz4, b"a rig", Vec::new(), 3).unwrap();
        let file = format!("sapphire_livelink_{name}_{}.spack", std::process::id());
        let path = std::env::temp_dir().join(file);
        std::fs::write(&path, write_pack(vec![asset]).unwrap()).unwrap();
        path
    }

    /// Runs `tool` on a thread of its own against a device that answers every pack pushed with
    /// `outcome`, and returns what it returned. `tool` gets the device's address.
    fn with_device<T: Send + 'static>(
        outcome: PackOutcome,
        tool: impl FnOnce(SocketAddr) -> T + Send + 'static,
    ) -> T {
        let packs = Arc::new(LivePacks::new(MemoryPackSource::new()));
        let link = LiveLink::start(LinkMode::Listen(SocketAddr::from(([127, 0, 0, 1], 0))), packs).unwrap();
        let address = link.address();
        let tool = std::thread::spawn(move || tool(address));
        while !tool.is_finished() {
            match link.poll() {
                Some(Push::Pack { reply, .. }) => reply.reply(ReplyBody::PackApplied(outcome.clone())),
                Some(_) => panic!("the tool only pushes packs here"),
                None => std::thread::sleep(Duration::from_millis(1)),
            }
        }
        tool.join().unwrap()
    }

    fn failed_reload() -> PackOutcome {
        let failure = AssetFailure {
            id: AssetId::from_bytes([1; 16]),
            kind: AssetKind::Rig,
            error: "it doesn't decode".to_owned(),
        };
        PackOutcome { mounted: true, changed: 1, failed: vec![failure], ..PackOutcome::default() }
    }

    /// What `sapphire_livelink --addr <address> push <file>` returns, which sets its exit code.
    fn push_file(address: SocketAddr, file: PathBuf) -> anyhow::Result<()> {
        let args = ["--addr", &address.to_string(), "push", &file.display().to_string()].map(str::to_owned);
        run(args.to_vec())
    }

    /// A pushed document the device refuses is the tool's non-zero exit, with the device's own text: for
    /// a move set, the issue naming the move and the track.
    #[test]
    fn a_refused_document_is_a_failure_that_says_why() {
        let file = std::env::temp_dir().join(format!("sapphire_livelink_{}_x.moves.ron", std::process::id()));
        std::fs::write(&file, "(type: \"sapphire::moves::MoveSetDocument\", version: 1, data: ())").unwrap();
        let path = file.clone();
        let packs = Arc::new(LivePacks::new(MemoryPackSource::new()));
        let link = LiveLink::start(LinkMode::Listen(SocketAddr::from(([127, 0, 0, 1], 0))), packs).unwrap();
        let address = link.address();
        let tool = std::thread::spawn(move || {
            let mut client = Client::connect(address).unwrap();
            Item::Document(path).push(&mut client, &mut PackMoves::default(), &mut VecDeque::new())
        });
        while !tool.is_finished() {
            match link.poll() {
                Some(Push::Document { reply, .. }) => {
                    reply.refuse("x.moves.ron: move `light_1`, track `hitboxes`: past its end".to_owned());
                }
                Some(_) => panic!("the tool only pushes a document here"),
                None => std::thread::sleep(Duration::from_millis(1)),
            }
        }
        let error = tool.join().unwrap().expect_err("refused");
        let _ = std::fs::remove_file(&file);
        assert!(format!("{error:#}").contains("move `light_1`, track `hitboxes`"), "{error:#}");
    }

    /// What `status` prints of a fighter says which revision it reads and where its windows are.
    #[test]
    fn a_status_line_names_a_moves_revision_and_windows() {
        let line = attempt_line(&MoveAttempt {
            actor: 1,
            name: "light_1".to_owned(),
            revision: 1,
            newest_revision: 2,
            serial: 4,
            startup: 7,
            active: 3,
            recovery: 16,
            hit_windows: vec![TickWindow { from: 7, to: 10 }],
            cancel_windows: vec![TickWindow { from: 10, to: 22 }],
        });
        assert!(line.contains("light_1") && line.contains("revision 1 of 2"), "{line}");
        assert!(line.contains("7+3+16") && line.contains("hits at 7..10"), "{line}");
    }

    /// Review DV-7: scripts read the exit code, so a pack whose assets failed to reload mustn't
    /// exit as a success.
    #[test]
    fn a_push_whose_assets_failed_to_reload_is_a_failure() {
        let file = pack_file("failed");
        let path = file.clone();
        let result = with_device(failed_reload(), move |address| push_file(address, path));
        let _ = std::fs::remove_file(&file);
        let error = result.expect_err("an asset kept its version");
        assert!(error.to_string().contains("1 of the pushes failed"), "{error:#}");
    }

    #[test]
    fn a_push_whose_assets_reloaded_is_a_success() {
        let file = pack_file("reloaded");
        let path = file.clone();
        let outcome = PackOutcome { mounted: true, changed: 1, ..PackOutcome::default() };
        let result = with_device(outcome, move |address| push_file(address, path));
        let _ = std::fs::remove_file(&file);
        result.unwrap();
    }

    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    #[test]
    fn a_reconnected_watch_follows_the_new_session_and_keeps_queued_extras() {
        use sapphire_livelink::protocol::LiveDocument;
        let dir = std::env::temp_dir().join(format!("sapphire_livelink_restart_{}", std::process::id()));
        let extra = dir.join("extra.ron");
        let mut watcher = FileWatcher::new(DEBOUNCE).unwrap();
        let mut install = |cook: &str, source: &str| {
            let status = DeviceStatus {
                cook: cook.into(),
                documents: vec![LiveDocument { source: source.into(), ..LiveDocument::default() }],
                ..DeviceStatus::default()
            };
            Subscriptions::install(&mut watcher, Some(&dir), std::slice::from_ref(&extra), &status).unwrap()
        };
        let camera = "crates/sapphire_camera/default_camera.ron";
        let cues = "crates/sapphire_cues/default_cues.ron";
        let old = install("desktop", camera);
        let new = install("mobile", cues);
        let same = install("mobile", cues);
        assert_eq!(same.documents, new.documents);
        assert_eq!(same.packs, new.packs);
        let mobile = dir.join("mobile/shared.spack");
        std::fs::write(&mobile, []).unwrap();
        let mut pending = VecDeque::from([
            Item::Document(sources::repository_file(camera)),
            Item::Pack(dir.join("desktop/shared.spack")),
            Item::Document(extra.clone()),
        ]);
        new.reconcile(&old, &mut pending, 0).unwrap();
        same.reconcile(&new, &mut pending, 0).unwrap();
        assert_eq!(
            pending,
            [Item::Document(extra), Item::Document(sources::repository_file(cues)), Item::Pack(mobile)]
        );
        drop(watcher);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_failed_shader_scan_keeps_documents_and_retries_the_whole_batch() {
        let dir = std::env::temp_dir().join(format!("sapphire_livelink_retry_{}", std::process::id()));
        let accepted = vec![String::from("a.wgsl"), String::from("b.wgsl")];
        let doc = Item::Document(dir.join("move.ron"));
        let mut items = VecDeque::from([Item::Shaders(vec![dir.join("a.wgsl")]), doc.clone()]);
        assert!(queue_shaders(&dir, &accepted, &mut items).is_some());
        assert_eq!(items.front(), Some(&doc));
        assert_eq!(items.len(), 1);
        std::fs::create_dir_all(&dir).unwrap();
        for name in &accepted {
            std::fs::write(dir.join(name), "").unwrap();
        }
        assert!(queue_shaders(&dir, &accepted, &mut items).is_none());
        assert_eq!(items, [doc, Item::Shaders(vec![dir.join("a.wgsl"), dir.join("b.wgsl")])]);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A shader batch is built again for each session, behind what already waited, with whatever files
    /// the folder holds by then. It's still the push that closed the connection.
    #[test]
    fn a_push_that_closes_the_connection_twice_is_not_tried_a_third_time() {
        let shaders = |names: &[&str]| Item::Shaders(names.iter().map(PathBuf::from).collect());
        let doc = Item::Document("move.ron".into());
        let mut retry = Retry(Some(shaders(&["lit.wgsl"])));
        // `reconcile` dropped the batch and asks for another, which lands behind the document.
        let mut items = VecDeque::from([doc.clone()]);
        retry.keep(&items, true);
        items.push_back(shaders(&["lit.wgsl", "post.wgsl"]));
        let tried: Vec<bool> = items.iter().map(|item| retry.is(item)).collect();
        assert_eq!(tried, [false, true]);
        assert!(!retry.is(&items[1]), "the next save starts afresh");

        // The new app takes no shaders, or not that document: nothing to try again.
        let mut retry = Retry(Some(shaders(&["lit.wgsl"])));
        retry.keep(&VecDeque::new(), false);
        assert!(!retry.is(&items[1]));
        let mut retry = Retry(Some(doc.clone()));
        retry.keep(&VecDeque::new(), true);
        assert!(!retry.is(&doc));
        let mut retry = Retry(Some(doc.clone()));
        retry.keep(&items, false);
        assert!(retry.is(&doc));
    }

    #[test]
    fn shader_watch_uses_the_devices_files_but_explicit_push_keeps_unknown_names() {
        let dir = std::env::temp_dir().join(format!("sapphire_livelink_wgsl_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let accepted = vec![String::from("post.wgsl"), String::from("lit.wgsl")];
        for name in ["post.wgsl", "post-old.wgsl", ".backup.wgsl", "lit.wgsl"] {
            std::fs::write(dir.join(name), "").unwrap();
        }
        assert!(!accepted_shader(Path::new(".backup.wgsl"), &accepted));
        assert!(!accepted_shader(Path::new("post-old.wgsl"), &accepted));
        assert!(accepted_shader(Path::new("post.wgsl"), &accepted));
        let Item::Shaders(files) = shader_batch(&dir, &accepted).unwrap() else { unreachable!() };
        assert_eq!(files, [dir.join("lit.wgsl"), dir.join("post.wgsl")]);
        let backup = vec![dir.join("post-old.wgsl")];
        let explicit = Item::from_files(backup.clone()).unwrap();
        assert!(matches!(&explicit[..], [Item::Shaders(files)] if files == &backup));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A document named on the command line is often one the device already listed, under another
    /// spelling of its path. Watched twice it's pushed twice per save, and the device counts two edits.
    #[test]
    fn a_document_named_twice_is_watched_once() {
        let dir = std::env::temp_dir().join(format!("sapphire_livelink_once_{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let file = dir.join("a.moves.ron");
        std::fs::write(&file, "").unwrap();
        let other = dir.join("b.moves.ron");
        std::fs::write(&other, "").unwrap();
        let spelled_otherwise = dir.join("sub").join("..").join("a.moves.ron");
        let not_here = dir.join("not_here.moves.ron");

        let paths = [file.clone(), other.clone(), spelled_otherwise, file.clone(), not_here.clone()];
        let once = each_once(paths);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(once, [file, other, not_here]);
    }

    /// `watch` logs what `Item::push` returns and goes on: on the same connection, since only a
    /// connection that closed makes it connect again.
    #[test]
    fn a_failed_reload_leaves_the_connection_open_for_watch() {
        let file = pack_file("watch");
        let path = file.clone();
        let (result, closed) = with_device(failed_reload(), move |address| {
            let mut client = Client::connect(address).unwrap();
            let result = Item::Pack(path).push(&mut client, &mut PackMoves::default(), &mut VecDeque::new());
            (result, client.is_closed())
        });
        let _ = std::fs::remove_file(&file);
        assert!(result.is_err());
        assert!(!closed);
    }
}
