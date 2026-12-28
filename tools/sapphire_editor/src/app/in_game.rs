//! Play in game (M6 T19): [`Command::PlayInGame`] starts a game as a child process ([`crate::game`]) and points the
//! link at it once it says where it listens; while it plays, every save goes to it (each document a game takes as
//! text, [`takes_live`]), and every pack a save's cook rewrites after that cook lands. [`Command::StopGame`] kills it
//! and puts the link back where it was. A game that stops by itself does the same, and the device pane shows its
//! status and the end of its log: nothing of the editor's (its documents, their undo, the journal) is touched.
//!
//! A script waits for the game: a [`Command::PlayInGame`] until the game answers, and each command after it until
//! what it pushed is answered, its saves' cooks landed first, so the next command sees what the game made of the
//! last, and fails on a push the game refused (`settle_game`). What's saved or cooked while a game starts is held
//! and sent once it says where it listens.

use std::path::{Path, PathBuf};
use std::time::Duration;

use super::*;
use crate::cook::Cooked;
use crate::game::{GameTarget, Sandbox, takes_live};
use crate::link::PushKind;

/// How long a script waits for a game it started to answer: a cold start builds its scene's pipelines, slowly on a
/// CPU rasterizer.
pub const GAME_STARTUP: Duration = Duration::from_secs(300);
/// How long a script waits for what it pushed to a game to be answered: a pack's swap is up to a minute.
pub const GAME_ANSWER: Duration = Duration::from_secs(120);

/// What a save or a cook had for a game that hadn't said where it listens yet: sent once it has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Held {
    /// A save or an explicit preview, independent of further edits and the lifetime of the document.
    Document { origin: String, text: String },
    /// A pack file a cook wrote.
    Pack(PathBuf),
}

impl Editor {
    /// Starts games with `launcher` from now on, rather than the dev sandbox: a test's stand-in.
    pub fn play_with(&mut self, launcher: Box<dyn Launcher>) {
        self.launcher = Some(launcher);
    }

    /// The game playing, if one is.
    #[must_use]
    pub const fn game(&self) -> Option<&Game> {
        self.game.as_ref()
    }

    /// The last game that stopped by itself, until another plays.
    #[must_use]
    pub const fn game_died(&self) -> Option<&GameDied> {
        self.game_died.as_ref()
    }

    /// Includes a Play waiting for the cook. It already owns the link and takes saves.
    pub(super) fn game_target(&self) -> Option<&GameTarget> {
        self.waiting_game.as_ref().or_else(|| self.game.as_ref().map(Game::target))
    }

    /// Starts a game on `target`, in place of any playing, on the editor's cook.
    pub(super) fn play_in_game(&mut self, target: &GameTarget) {
        if matches!(target, GameTarget::Record { .. }) && self.in_frame {
            self.refuse("a fixed-length recording needs a headless script");
            return;
        }
        if !self.in_frame && !self.finish_game_save() {
            return;
        }
        if let Some(died) = self.game_died.take() {
            died.forget();
        }
        self.discard_game_pushes();
        if let Some(game) = self.game.take() {
            game.stop();
        }
        self.waiting_game = None;
        self.cooked_since_play = false;
        // Serialize recordings so a slow previous run cannot overwrite a newer one.
        let saving =
            self.saving_game.is_some() && matches!(target, GameTarget::Scenario { keep: Some(_), .. });
        if saving || self.cooker.as_ref().is_some_and(Cooker::is_busy) {
            self.reserve_game_link();
            self.waiting_game = Some(target.clone());
            let pending = if saving { "recording" } else { "cook" };
            self.say(Notice { text: format!("waiting for the {pending} to play {target}"), trouble: false });
        } else if let Err(why) = self.start_game(target) {
            self.refuse(why);
        }
    }

    /// A window polls for this. A script drains the queue first, including saves made during an earlier cook.
    pub(super) fn start_waiting_game(&mut self) -> Result<(), String> {
        if self.cooker.as_ref().is_some_and(Cooker::is_busy)
            || (self.saving_game.is_some()
                && matches!(&self.waiting_game, Some(GameTarget::Scenario { keep: Some(_), .. })))
        {
            return Ok(());
        }
        let Some(target) = self.waiting_game.take() else { return Ok(()) };
        if self.cooked_since_play
            && let Some(refusal) = self.cook_refusal()
        {
            let why = format!("can't play {target}: cook refused: {}", refusal.message);
            self.link_back();
            return Err(why);
        }
        self.start_game(&target)
    }

    /// Hold pushes until the game says where it listens. Keep the original address across a second Play.
    fn reserve_game_link(&mut self) {
        self.link_before_game.get_or_insert(self.link.address());
        self.link.set_address(None);
    }

    fn start_game(&mut self, target: &GameTarget) -> Result<(), String> {
        let started = match &self.launcher {
            Some(launcher) => Game::start(launcher.as_ref(), target.clone()),
            None => match self.game_binary.clone().or_else(Sandbox::beside_editor) {
                Some(binary) => Game::start(&Sandbox::new(binary, self.content.clone()), target.clone()),
                None => Err("no dev sandbox to play in: --game names one".to_owned()),
            },
        };
        match (started, target) {
            (Ok(game), GameTarget::Record { keep, .. }) => {
                if self.link_before_game.is_some() {
                    self.link_back();
                }
                game.wait_and_keep(keep, GAME_STARTUP + GAME_ANSWER)?;
                self.say(Notice { text: format!("recorded {target} at {}", keep.display()), trouble: false });
                Ok(())
            }
            (Ok(game), _) => {
                self.reserve_game_link();
                self.game = Some(game);
                self.game_died = None;
                self.say(Notice { text: format!("playing {target} in the game"), trouble: false });
                Ok(())
            }
            (Err(why), _) => {
                if self.link_before_game.is_some() {
                    self.link_back();
                }
                Err(why)
            }
        }
    }

    /// Stops the game playing.
    pub(super) fn stop_game(&mut self) {
        if self.waiting_game.take().is_some() {
            self.link_back();
            self.say(Notice { text: "cancelled Play".to_owned(), trouble: false });
            return;
        }
        let Some(game) = self.game.take() else {
            self.refuse("no game is playing");
            return;
        };
        // A scenario's recording kept goes where it's asked to, once the game has quit and written it (M6 T21).
        let keep = match game.target() {
            GameTarget::Scenario { keep: Some(keep), .. } => Some(keep.clone()),
            _ => None,
        };
        self.link_back();
        let Some(keep) = keep else {
            game.stop();
            self.say(Notice { text: "stopped the game".to_owned(), trouble: false });
            return;
        };
        if !self.in_frame {
            self.report_game_save(game_kept(game, &keep));
            return;
        }
        match std::thread::Builder::new()
            .name("save game recording".to_owned())
            .spawn(move || game_kept(game, &keep))
        {
            Ok(task) => {
                self.saving_game = Some(task);
                self.say(Notice { text: "saving the game recording".to_owned(), trouble: false });
            }
            Err(error) => self.refuse(format!("cannot save the game recording: {error}")),
        }
    }

    fn report_game_save(&mut self, kept: Result<String, String>) {
        match kept {
            Ok(text) => self.say(Notice { text, trouble: false }),
            Err(why) => self.refuse(why),
        }
    }

    /// Join only on shutdown, in a headless session, or after the task has finished.
    pub(super) fn finish_game_save(&mut self) -> bool {
        let Some(task) = self.saving_game.take() else { return true };
        let result = task.join().unwrap_or_else(|_| Err("saving the game recording failed".to_owned()));
        let saved = result.is_ok();
        self.report_game_save(result);
        saved
    }

    /// Includes the last frame's terrain retries when a child exits on its own.
    fn discard_game_pushes(&mut self) {
        self.game_held.clear();
        self.game_pushes.clear();
        self.live_zone = None;
        self.live_zone_problem = None;
        self.live_sent.clear();
        self.live_whole.clear();
        self.live_healed.clear();
        self.live_terrain = None;
    }

    /// Puts the link back where it was before a game took it.
    fn link_back(&mut self) {
        self.discard_game_pushes();
        let address = self.link_before_game.take().flatten();
        self.address_text = address.map(|address| address.to_string()).unwrap_or_default();
        self.link.set_address(address);
    }

    /// Looks at the game playing, every pass: whether it has said where it listens, and whether it has stopped.
    pub(super) fn poll_game(&mut self) {
        if self.saving_game.as_ref().is_some_and(std::thread::JoinHandle::is_finished) {
            self.finish_game_save();
        }
        let Some(game) = &mut self.game else { return };
        if let Some(died) = game.poll() {
            self.game = None;
            self.link_back();
            self.say(Notice {
                text: format!("the game stopped by itself ({}): the device pane has its log", died.status),
                trouble: true,
            });
            self.game_died = Some(died);
            return;
        }
        if self.link.address().is_none()
            && let Some(address) = game.address()
        {
            self.address_text = address.to_string();
            self.link.set_address(Some(address));
            for held in std::mem::take(&mut self.game_held) {
                match held {
                    Held::Document { origin, text } => self.push_document(origin, text),
                    Held::Pack(file) => self.push_pack_file(file),
                }
            }
        }
    }

    /// Whether a game playing has document `id` from its save.
    pub(super) fn game_takes(&self, id: AssetId) -> bool {
        self.game_target().is_some() && self.documents.path(id).and_then(Kind::of).is_some_and(takes_live)
    }

    /// Documents `saved` were written: each a game playing takes as text goes to it, by its file's name.
    pub(super) fn push_to_game(&mut self, saved: &[AssetId]) {
        for id in saved {
            if !self.game_takes(*id) {
                continue;
            }
            let (Some(path), Some(document)) = (self.documents.path(*id), self.documents.any(*id)) else {
                continue;
            };
            let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
            self.push_document(name, document.text().to_owned());
        }
    }

    /// The latest request for a file supersedes any waiting for the game to listen.
    pub(super) fn push_document(&mut self, origin: String, text: String) {
        if self.game_target().is_some() {
            if self.link.address().is_none() {
                self.game_held
                    .retain(|held| !matches!(held, Held::Document { origin: name, .. } if name == &origin));
                self.game_held.push(Held::Document { origin, text });
                return;
            }
            self.pushed_to_game(&origin, PushKind::Document);
        }
        self.link.push(origin, text);
    }

    /// A stroke's runs into the tiles of terrain `terrain` (M6 W14b), for a game playing the zone that names it
    /// (`--zone`, its stem the zone document's): kept until the frame ends, merged with the frame's other dabs a tile
    /// at a time, a later run landing over an earlier. A stroke's first dab on a tile sends the tile whole instead
    /// (its body, in runs a frame carries: about 50 KB at 65 samples a side), so a game started on an older cook is
    /// made good at the next stroke there; a push it refused or missed is made good at once
    /// ([`Self::heal_live_terrain`]). A game playing anything else takes the terrain from the save's cook, as one
    /// still starting does.
    pub(super) fn live_terrain(&mut self, terrain: AssetId, stroked: crate::terrain::Stroked) {
        self.send_terrain(terrain, stroked, false);
    }

    fn send_terrain(&mut self, terrain: AssetId, mut stroked: crate::terrain::Stroked, whole_tiles: bool) {
        use sapphire_livelink::protocol::{TerrainEdit, TileWrite, TileWrites};

        let Some(GameTarget::Zone(playing)) = self.game.as_ref().map(Game::target) else { return };
        if stroked.tiles.is_empty() {
            return;
        }
        let (zone, another) = {
            let mut matching = crate::terrain::zones_naming(&self.documents, terrain).filter(|&id| {
                self.documents.path(id).and_then(|path| Kind::Zone.stem(path)) == Some(playing.as_str())
            });
            let Some(zone) = matching.next() else { return };
            (zone, matching.next())
        };
        if another.is_some() || self.live_zone.is_some_and(|sent| sent != zone) {
            self.live_zone_problem =
                Some(format!("terrain changed locally but not sent: ambiguous zone {playing}"));
            return;
        }
        self.live_zone_problem = None;
        self.live_zone = Some(zone);
        // Retries and undo already carry entire tiles. They do not begin another stroke.
        if !whole_tiles {
            let first: Vec<_> = (stroked.tiles.iter())
                .map(|(cell, _)| *cell)
                .filter(|&cell| self.live_whole.insert((terrain, cell)))
                .collect();
            for (cell, whole) in crate::terrain::whole_tiles(&self.documents, terrain, first).tiles {
                if let Some((_, writes)) = stroked.tiles.iter_mut().find(|(at, _)| *at == cell) {
                    *writes = whole;
                }
            }
        }
        // Its digest now, while the document holds what the runs make (an undo before the frame's end is then seen).
        for (cell, _) in &stroked.tiles {
            if let Some(bytes) = crate::terrain::tile_bytes(&self.documents, terrain, *cell) {
                self.live_sent.insert((terrain, *cell), digest(bytes));
            }
        }
        let tiles = (stroked.tiles.into_iter())
            .map(|(cell, writes)| TileWrites {
                cell: [cell.x, cell.z],
                writes: (writes.into_iter())
                    .map(|write| TileWrite { at: write.at as u32, bytes: write.bytes })
                    .collect(),
            })
            .collect();
        let edit = TerrainEdit { zone, side: stroked.side, tiles };
        match &mut self.live_terrain {
            Some((pending, frame)) if *pending == terrain => frame.merge(edit),
            _ => {
                self.push_live_terrain();
                self.live_terrain = Some((terrain, edit));
            }
        }
    }

    /// Pushes the frame's brush runs to the game ([`Self::live_terrain`]), by the terrain document's file name: once
    /// a frame, at its end. The link merges them into a push of that file still waiting for its thread, so a frame
    /// the thread hasn't sent loses none. Dropped while the game hasn't said where it listens: it starts on the
    /// cook, and the stroke's save cooks again.
    pub(super) fn push_live_terrain(&mut self) {
        let Some((terrain, edit)) = self.live_terrain.take() else { return };
        let address = self.game.as_mut().and_then(Game::address);
        if address.is_none() || address != self.link.address() {
            // The game never had these: the rest of the stroke sends each whole once it listens.
            for tile in &edit.tiles {
                let cell = sapphire_zone::grid::CellCoord { x: tile.cell[0], z: tile.cell[1] };
                self.live_whole.remove(&(terrain, cell));
                self.live_sent.remove(&(terrain, cell));
            }
            return;
        }
        let Some(name) = self.documents.path(terrain).and_then(Path::file_name) else { return };
        let name = name.to_string_lossy().into_owned();
        self.pushed_to_game(&name, PushKind::Terrain(edit.zone, edit.side));
        self.link.push_terrain(name, edit);
    }

    /// Heals the game's tiles a terrain push didn't land on (M6 W14c): on a refusal or a push that failed, a part of
    /// one lost mid-tile among them, each of its tiles goes whole once more, from the document as it is now, behind
    /// whatever of the stroke went since, so the game's copies are the editor's again with no further stroke. Once,
    /// until the game takes a push of that tile: a heal that doesn't land either sends nothing more, so a game that
    /// refuses every push (a replay) isn't sent the tiles over and over. Called after each look at the link's
    /// answers; outside a frame what it sends goes at once, inside one at the frame's end.
    pub(super) fn heal_live_terrain(&mut self) {
        let answers = self.link.take_terrain_answers();
        if answers.is_empty() || !matches!(self.game.as_ref().map(Game::target), Some(GameTarget::Zone(_))) {
            return;
        }
        for answer in answers {
            let Some(terrain) = self.live_terrain_named(&answer.origin) else { continue };
            let cells =
                (answer.cells.iter()).map(|cell| sapphire_zone::grid::CellCoord { x: cell[0], z: cell[1] });
            if answer.took {
                for cell in cells {
                    self.live_healed.remove(&(terrain, cell));
                }
                continue;
            }
            let lost: Vec<_> = cells.filter(|&cell| self.live_healed.insert((terrain, cell))).collect();
            if lost.is_empty() {
                continue;
            }
            tracing::info!(
                origin = %answer.origin,
                tiles = lost.len(),
                "a terrain push didn't land: its tiles go whole again"
            );
            let whole = crate::terrain::whole_tiles(&self.documents, terrain, lost);
            self.send_terrain(terrain, whole, true);
        }
        if !self.in_frame {
            self.push_live_terrain();
        }
    }

    /// The terrain document a push to the game playing was of, by its file's name: one of those it has taken.
    fn live_terrain_named(&self, origin: &str) -> Option<AssetId> {
        let mut terrains = self.live_sent.keys().map(|(terrain, _)| *terrain);
        terrains.find(|&terrain| {
            self.documents.path(terrain).and_then(Path::file_name).is_some_and(|name| name == origin)
        })
    }

    /// After a cancel, an undo or a redo (M6 W14b): each tile a game took whose document no longer holds what it took
    /// goes to it whole, so its live copy is the editor's tile again; and the next stroke starts afresh, its first
    /// dab on each tile sending it whole.
    pub(super) fn resync_live_terrain(&mut self) {
        self.live_whole.clear();
        if !matches!(self.game.as_ref().map(Game::target), Some(GameTarget::Zone(_)))
            || self.live_sent.is_empty()
        {
            return;
        }
        let mut moved: std::collections::BTreeMap<AssetId, Vec<sapphire_zone::grid::CellCoord>> =
            std::collections::BTreeMap::new();
        for (&(terrain, cell), &sent) in &self.live_sent {
            let now = crate::terrain::tile_bytes(&self.documents, terrain, cell).map(digest);
            if now.is_some_and(|now| now != sent) {
                moved.entry(terrain).or_default().push(cell);
            }
        }
        for (terrain, cells) in moved {
            let whole = crate::terrain::whole_tiles(&self.documents, terrain, cells);
            self.send_terrain(terrain, whole, true);
        }
    }

    /// A save's cook landed: each pack file it wrote goes to a game playing, which takes the assets that changed.
    pub(super) fn push_packs_to_game(&mut self, cooked: &Cooked) {
        if self.game.is_none() {
            return;
        }
        for file in &cooked.files {
            self.push_pack_file(file.clone());
        }
    }

    /// Pushes the pack file `file` by its stem, as `cargo xtask link push` does: a part of a pack in parts by its
    /// own (`shared.1`). Held while the game hasn't said where it listens.
    fn push_pack_file(&mut self, file: PathBuf) {
        if self.link.address().is_none() {
            let held = Held::Pack(file);
            if !self.game_held.contains(&held) {
                self.game_held.push(held);
            }
            return;
        }
        let Some(name) = file.file_stem().and_then(|stem| stem.to_str()).map(str::to_owned) else { return };
        self.pushed_to_game(&name, PushKind::Pack);
        self.link.push_pack(name, file);
    }

    /// A script's wait for the game, after each command: while one plays, its saves' cooks land, then it waits until
    /// the game has answered at all and has answered everything pushed. `Err` if the game stopped by itself, or
    /// didn't answer in time, with the end of its log.
    pub(super) fn settle_game(&mut self) -> Result<(), String> {
        if self.game_target().is_none() {
            return Ok(());
        }
        self.finish_cooks();
        self.start_waiting_game()?;
        if self.game.is_none() {
            // A finite recording already finished and released the link.
            return Ok(());
        }
        let started = Stopwatch::start();
        loop {
            self.link.poll();
            self.poll_game();
            self.heal_live_terrain();
            let answered = self.link.device().is_some();
            if !self.link.is_waiting() && self.game_held.is_empty() {
                self.refused_by_game()?;
                if answered && self.game.is_some() {
                    return Ok(());
                }
            }
            let Some(game) = &self.game else {
                let died = self.game_died.as_ref().map_or_else(String::new, |died| {
                    format!("the game stopped by itself ({}):\n{}", died.status, died.log.join("\n"))
                });
                return Err(died);
            };
            let patience = if answered { GAME_ANSWER } else { GAME_STARTUP };
            if started.elapsed() >= patience {
                let what = if answered { "answer what was pushed" } else { "answer" };
                return Err(format!(
                    "the game didn't {what} in {} s: {}; its log is {}",
                    patience.as_secs(),
                    self.link.trouble().unwrap_or("no trouble said"),
                    game.log_path().display()
                ));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Notes that `origin` went to the game, once each, for a script's wait to read its answer.
    fn pushed_to_game(&mut self, origin: &str, kind: PushKind) {
        if !self.game_pushes.iter().any(|(file, what)| file == origin && *what == kind) {
            self.game_pushes.push((origin.to_owned(), kind));
        }
    }

    /// What the game made of what this command pushed it: `Err` naming each push it refused or that failed.
    fn refused_by_game(&mut self) -> Result<(), String> {
        let pushed = std::mem::take(&mut self.game_pushes);
        let terrain_problem = self.live_zone_problem.take();
        let refused: Vec<String> = pushed
            .iter()
            .filter_map(|key @ (origin, _)| match self.link.answer_for(key) {
                None => Some(format!("{origin}: no answer from the game")),
                Some(Pushed::Took { .. }) => None,
                Some(Pushed::ReloadFailed(outcome)) => {
                    Some(format!("{origin}: {}", crate::link::pack_report(outcome)))
                }
                Some(Pushed::Refused(refusals)) => {
                    let why: Vec<&str> = refusals.iter().map(|refusal| refusal.message.as_str()).collect();
                    Some(format!("the game refused {origin}: {}", why.join("; ")))
                }
                Some(Pushed::Failed(why)) => Some(format!("{origin} didn't reach the game: {why}")),
            })
            .chain(terrain_problem)
            .collect();
        if refused.is_empty() { Ok(()) } else { Err(refused.join("\n")) }
    }

    /// The device pane's game: what plays, Play and Stop, what each file pushed to it came to, and the end of the log
    /// of one that stopped by itself.
    pub(super) fn game_panel(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Game").small().strong());
            match self.game_target() {
                Some(target) => {
                    let status = if self.waiting_game.is_some() { "waiting to play" } else { "playing" };
                    ui.label(format!("{status} {target}"));
                    if ui.button("Stop").clicked() {
                        self.asked.push(Command::StopGame);
                    }
                }
                None => {
                    if let Some(stem) = self.current_zone_stem()
                        && ui.button("Play this zone").clicked()
                    {
                        self.asked.push(Command::PlayInGame(GameTarget::Zone(stem)));
                    }
                    if ui.button("Play a fight").clicked() {
                        let fight = GameTarget::Arena { script: "attempts".to_owned() };
                        self.asked.push(Command::PlayInGame(fight));
                    }
                }
            }
        });
        if let Some(game) = &self.game
            && self.link.address().is_none()
        {
            ui.label(
                RichText::new(format!(
                    "starting (process {}): its log is {}",
                    game.id(),
                    game.log_path().display()
                ))
                .small()
                .color(Color32::from_gray(150)),
            );
        }
        if self.game.is_some() {
            if let Some(problem) = &self.live_zone_problem {
                ui.colored_label(Color32::from_rgb(255, 130, 115), problem);
            }
            for (file, pushed) in self.link.answers() {
                let (color, said) = match pushed {
                    Pushed::Took { owner, milliseconds } => (
                        Color32::from_rgb(120, 214, 130),
                        format!("{file}: took it in {milliseconds} ms: {owner}"),
                    ),
                    Pushed::ReloadFailed(outcome) => (
                        Color32::from_rgb(255, 130, 115),
                        format!("{file}: {}", crate::link::pack_report(outcome)),
                    ),
                    Pushed::Refused(refusals) => (
                        Color32::from_rgb(255, 130, 115),
                        format!("{file}: refused, {} problems: it keeps what it had", refusals.len()),
                    ),
                    Pushed::Failed(why) => {
                        (Color32::from_rgb(235, 190, 110), format!("{file}: not pushed: {why}"))
                    }
                };
                ui.label(RichText::new(said).small().color(color));
            }
        }
        if let Some(died) = &self.game_died {
            ui.colored_label(
                Color32::from_rgb(255, 130, 115),
                format!("The game ({}) stopped by itself: {}", died.target, died.status),
            );
            egui::ScrollArea::vertical().id_salt("game log").max_height(160.0).show(ui, |ui| {
                ui.label(RichText::new(died.log.join("\n")).small().monospace());
            });
            ui.label(
                RichText::new(format!("its whole log: {}", died.log_path.display()))
                    .small()
                    .color(Color32::from_gray(150)),
            );
        }
        ui.separator();
    }

    /// The current document's stem, if it's a zone: what `--zone` plays.
    fn current_zone_stem(&self) -> Option<String> {
        Kind::Zone.stem(self.current()?.path()).map(str::to_owned)
    }
}

/// Stops `game` keeping its recording at `keep`, and says so, or why it couldn't.
fn game_kept(game: Game, keep: &Path) -> Result<String, String> {
    game.stop_keeping(keep)
        .map(|()| format!("stopped the game, its recording kept at {}", keep.display()))
        .map_err(|why| format!("stopped the game, keeping no recording: {why}"))
}

/// A tile's digest, for telling whether the game still holds what it took (M6 W14b): within a run only.
fn digest(bytes: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restoring_the_device_discards_a_childs_pending_tile_retry() {
        let device = "127.0.0.1:9".parse().expect("device");
        let mut editor = Editor::new(Options { link: Some(device), ..Options::default() });
        editor.reserve_game_link();
        editor.link.set_address(Some("127.0.0.1:10".parse().expect("child")));
        let zone = AssetId::from_bytes([1; 16]);
        let terrain = AssetId::from_bytes([2; 16]);
        let cell = sapphire_zone::grid::CellCoord { x: 0, z: 0 };
        editor.live_zone = Some(zone);
        editor.live_whole.insert((terrain, cell));
        editor.live_sent.insert((terrain, cell), 42);
        editor.live_healed.insert((terrain, cell));
        let tile = sapphire_livelink::protocol::TileWrites { cell: [0, 0], writes: Vec::new() };
        let edit = sapphire_livelink::protocol::TerrainEdit { zone, side: 65, tiles: vec![tile] };
        editor.live_terrain = Some((terrain, edit));

        editor.link_back();
        assert_eq!(editor.link.address(), Some(device));
        assert!(editor.live_terrain.is_none() && editor.live_zone.is_none());
        assert!(editor.live_whole.is_empty() && editor.live_sent.is_empty() && editor.live_healed.is_empty());
        editor.push_live_terrain();
        assert!(!editor.link.is_waiting());
    }
}
