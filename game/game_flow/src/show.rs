//! What stands on the game's stage (M3 S2, U7, G1): a fight, its HUD, the bindings that play it and the
//! menus, with the title over them all until someone starts.
//!
//! **With a game** ([`GameShow::with_game`]), its flow decides: the title stands the run it would open, a new
//! game or a continue plays it or restarts under the wipe, a pause can go back to the title, a fall restarts
//! at the save and a win goes back to the title. The flow acts on a run only between its steps, by what the
//! run records ([`Game`]). **With none,** the fight that stands is the run, as a replay's is: the title's
//! new game opens it, from its start if it's been played, and its continue goes on with it.
//!
//! **Conversations (M3 Q2b):** after each step the fight's dialogue runner looks for a trigger that opens one,
//! the panel's commands go to it, and the dialogue screen follows it before the menus draw. While one's open
//! the fight holds its steps, and the panel has the presses. [`GameShow::take_dialogue_ended`] says when one
//! closed. With a game, a beat's dialogue opens on the same runner, and its end is the flow's to go on from.
//!
//! **Leaving the foreground, and a lost device (M4 S6):** [`GameShow::leave_foreground`] pauses a run someone's
//! playing and writes what's on its way to disk, so a phone that never brings the app back loses nothing kept,
//! and one that does lands on the pause. A lost device takes the stage with this show: the next show, on the
//! next device, is made from the save, or from the progress that never reached it ([`Reload::unsaved`]), and
//! [`GameShow::reload_from`] takes it back to where that has it.
//!
//! **A playtest (M4 F1)** keeps what the app's session asks of the show, and only once asked: the pause's mark,
//! which [`GameShow::offer_marks`] puts on the pause and [`GameShow::take_mark`] hears, and each run's file and
//! checksums as it ends, which [`GameShow::keep_ended_runs`] keeps for [`GameShow::take_ended_runs`]. A store
//! build asks neither, and its pause has no mark.
//!
//! **The build's version (0.1.0)** is the app's to give: [`GameShow::show_version`] puts its label on the title.

use std::time::Duration;

use game_combat::combat::{Combat, CombatOption, RunSoFar, read_bindings};
use game_combat::dialogue::{DialogueEnded, DialogueRunError};
use game_combat::documents::{DocumentReader, FightDocuments, error_chain};
use game_combat::fight::{FightStand, NextRun};
use game_ui::dialogue::DialoguePanel;
use game_ui::hud::{FightHud, HudMode, HudOptions, OffscreenDisplay, ShownFight};
use game_ui::menus::{
    CharacterModel, GameMenus, HudModel, MenuCommand, MenuDocument, MenuScreen, MenuSetup, PLAYER_SPEAKER,
    PlayerSettings, ScreenModel,
};
use game_ui::photo::{PhotoAsk, PhotoModel};
use game_ui::wipe::ZoneWipe;
use sapphire_controls::{CombatControls, ControlsError, default_bindings};
use sapphire_ecs::prelude::Entity;
use sapphire_gameplay::{ActorId, DialogueId};
use sapphire_input::{InputBindings, InputMap};
use sapphire_platform::{
    AppInitError, ContentFs, Event, GamepadEvent, LifecycleEvent, Os, Timestamp, TouchPhase, Window,
    WindowEvent,
};
use sapphire_render::quality::TierId;
use sapphire_render::{PipelineInventory, Renderer, UiPageState, VfxFrame};
use sapphire_rhi::GpuContext;
use sapphire_serialize::AssetId;
use sapphire_stage::audio::{CueSounds, Heard};
use sapphire_stage::bodies::{Finished, List, Posing};
use sapphire_stage::content::{Content, LaidWeather};
use sapphire_stage::scene::{Scene, StreamSettings};
use sapphire_stage::{ContentChanges, FrameLaps, Placing, SceneShow};
use sapphire_time::{FixedStepDriver, FixedSteps, Stopwatch};

use sapphire_math::Vec2;
use sapphire_ui::{Atlas, UiDrawList};

use crate::LOG_TARGET;
use crate::flow::{After, FlowAction, FlowCommand, FlowState, WipeAsk};
use crate::game::{FlowContent, Game, GameSetup, Unsaved};
use crate::menus::{flow_command, show_hud, show_save, show_title};
use crate::photo::{PhotoMode, Pictures, Publication, Saved};

/// `bindings`, a game's document, with the player's remaps and toggles over it, compiled; or the document as it
/// is, with a log line, if those don't compile, so a player's file can't stop the game.
fn players_map(settings: &PlayerSettings, bindings: &InputBindings) -> Result<InputMap, ControlsError> {
    match InputMap::new(settings.bindings_over(bindings)) {
        Ok(map) => Ok(map),
        Err(error) => {
            tracing::error!(target: LOG_TARGET, %error, "the player's bindings don't compile: the game's play");
            Ok(InputMap::new(bindings.clone())?)
        }
    }
}

/// Who a step with no fight on it asks the bindings for: see `read_bindings`.
const PLAYER: ActorId = ActorId::from_raw(1).expect("not zero");
/// The inset the character screen's document shows the character in.
const CHARACTER_INSET: u16 = 0;
/// How often a fight says how it's going.
const REPORT_EVERY: Duration = Duration::from_secs(1);

/// Where a game goes back to when its show ends for another, as on a new device after a lost one (M4 S6): what
/// [`GameShow::end_for_reload`] returns and [`GameShow::reload_from`] takes. The next show is made from what's
/// on disk, the save and the run's file, with these settings and what the disk hasn't got.
#[derive(Clone, Debug, PartialEq)]
pub struct Reload {
    /// What the player had chosen: what the next show is made with.
    pub settings: PlayerSettings,
    /// The progress that isn't in the save: what the next game's setup is made with.
    pub unsaved: Option<Box<Unsaved>>,
    /// A run was open, past the title.
    run: bool,
    /// Someone was playing it.
    played: bool,
    /// The interactive title was still waiting for acknowledgement.
    notice: bool,
    /// A choice that had to wait for warm-up on the previous device.
    pending: Option<FlowCommand>,
    picture: Saved,
    publishing: Option<Publication>,
}

/// See this module.
pub struct GameShow {
    /// Boxed, as the menus are: a show moves by value through a boot's frames on the main thread (M4 H4).
    pub shown: Box<ShownFight>,
    /// From [`Self::stand`] on.
    menus: Option<Box<GameMenus>>,
    /// What the menus start from.
    setup: MenuSetup,
    notice_source: Option<ContentFs>,
    /// What the HUD and the menus draw from: a frame's list has one atlas.
    atlas: Atlas,
    /// Whether the title's been left for the fight.
    fight_open: bool,
    /// Whether the fight's been opened since the app began: from then on the title has it to continue.
    fight_begun: bool,
    /// What the menus asked this frame.
    commands: Vec<MenuCommand>,
    settings_changed: bool,
    pub controls: CombatControls,
    /// The game's bindings document, which the player's remaps and toggles lie over (M4 A4).
    bindings: InputBindings,
    /// Where the camera looked as this frame's steps began: what a tick's stick means by forward.
    camera_yaw: f32,
    /// How long since the fight last said how it's going.
    report_in: Duration,
    /// Pipelines frames have built that the load didn't, as last said.
    first_uses: u32,
    /// The character standing in the character screen's inset while it's open (M3 U6).
    showcase: Option<Entity>,
    /// The dialogue screen on the fight's conversation (M3 Q2b).
    panel: DialoguePanel,
    /// The game's flow over its runs, if this is a game's show (M3 G1).
    game: Option<Game>,
    /// The bytes the player has to free for the boot's update, if the disk had no room for it
    /// ([`Self::set_room_short`]).
    room_short: Option<u64>,
    /// Whether the player's left, from the flow.
    left: bool,
    /// Whether the HUD offers to skip what's playing, as of the last frame that asked the flow: the pointer is
    /// let go and taken again by frames, so what the mouse does between two of them goes by the last.
    offers_skip: bool,
    /// The conversation a beat opened, until it ends.
    beat_dialogue: Option<DialogueId>,
    /// What a frame with no window stands for ([`Self::stand_for`]).
    offscreen: OffscreenDisplay,
    /// Whether the pause's mark was chosen since [`Self::take_mark`] last asked.
    mark_asked: bool,
    /// The look the wardrobe last asked for since [`Self::take_wear`] last asked (M6 W19).
    wear_asked: Option<u8>,
    /// Whether the settings' delete of the voice language's pack was confirmed since [`Self::take_delete_voices`]
    /// last asked (M6 U13b).
    delete_voices_asked: bool,
    /// Whether the settings' fetch of the voice language's pack was pressed since [`Self::take_fetch_voices`]
    /// last asked (M6 U13b).
    fetch_voices_asked: bool,
    /// The runs that ended since [`Self::take_ended_runs`] last asked, once [`Self::keep_ended_runs`] has
    /// asked for them.
    ended_runs: Option<Vec<RunSoFar>>,
    /// The restart's run, standing under the held wipe a part a frame (M4 H4).
    run_standing: Option<RunStanding>,
    /// Whether play waits for what the boot left to warm on the title ([`Self::warm_before_play`]).
    play_waits: bool,
    /// What play waits for, until the title's first frame asks for it.
    play_warm: Option<Box<PipelineInventory>>,
    /// What would have begun play while it waited, taken once it doesn't.
    held: Option<HeldPlay>,
    /// Photo mode, while its screen is up (M6 W18): `crate::photo::follow_photo` opens and closes it.
    pub(crate) photo: Option<Box<PhotoMode>>,
    pub(crate) pictures: Pictures,
    /// What photo mode's rows asked since `follow_photo` last acted on them.
    pub(crate) photo_asked: Vec<PhotoAsk>,
    /// Whether the frame drawing is photo mode's picture, which shows no interface.
    pub(crate) taking_picture: bool,
    /// Frames left after photo mode closes before the pause holds its picture: its cut left temporal AA no
    /// history, and the hold would keep that frame, unsettled, for the rest of the pause (M6 W18).
    pub(crate) settling_after_photo: u32,
}

/// What would begin play, held while it waits on the title for what the boot left to warm there
/// ([`GameShow::warm_before_play`], M4 C7).
#[derive(Debug, PartialEq)]
enum HeldPlay {
    /// The title's new game or continue, a row's or [`GameShow::choose`]'s.
    Command(FlowCommand),
    /// [`GameShow::open_fight`], for a show with no game's flow.
    OpenFight,
    /// [`GameShow::reload_from`], a show on a new device going back where the last one was.
    Reload(Box<Reload>),
}

/// Where a restart's run is, under the held wipe: prepared on the warm-up pool, then the last run ended on a
/// frame, then this one stood on the next, so no frame of the wipe holds all of it (M4 H4).
enum RunStanding {
    Preparing(NextRun),
    Ending(Box<Combat>),
    Standing(Box<Combat>),
}

fn read_documents(
    read: &dyn Fn(&str) -> Result<Vec<u8>, String>,
) -> Result<(FightDocuments, MenuDocument, Option<FlowContent>), String> {
    let (manifest, mut files) = DocumentReader::open(read)?;
    let fight = FightDocuments::from_manifest(&manifest, &mut files)?;
    let screens = MenuDocument::from_manifest(&manifest, &mut files)?;
    let flow = FlowContent::from_manifest(&manifest, &mut files)?;
    Ok((fight, screens, flow))
}

impl GameShow {
    /// A show with nothing on the scene yet, at the title, on `documents` (the game's own, or Sapphire's), with
    /// the game's `screens` (M3 U9) and as `settings` have it.
    pub fn new(
        documents: FightDocuments,
        screens: MenuDocument,
        settings: PlayerSettings,
    ) -> Result<Self, ControlsError> {
        let bindings = match &documents.bindings {
            Some(bindings) => bindings.clone(),
            None => default_bindings()?,
        };
        let controls = CombatControls::new(players_map(&settings, &bindings)?)?;
        let mut shown = Box::<ShownFight>::default();
        shown.fight.documents = documents;
        // iOS's guidelines leave leaving to the home gesture.
        let setup = MenuSetup {
            screens,
            settings,
            bindings: bindings.clone(),
            can_leave: Os::CURRENT != Os::Ios,
            can_mark: false,
            pseudo: false,
            version: String::new(),
        };
        Ok(Self {
            shown,
            menus: None,
            setup,
            notice_source: None,
            atlas: Atlas::paint(),
            fight_open: false,
            fight_begun: false,
            commands: Vec::with_capacity(8),
            settings_changed: false,
            controls,
            bindings,
            showcase: None,
            panel: DialoguePanel::default(),
            camera_yaw: 0.0,
            report_in: Duration::ZERO,
            first_uses: 0,
            game: None,
            room_short: None,
            left: false,
            offers_skip: false,
            beat_dialogue: None,
            offscreen: OffscreenDisplay::default(),
            mark_asked: false,
            wear_asked: None,
            delete_voices_asked: false,
            fetch_voices_asked: false,
            ended_runs: None,
            run_standing: None,
            play_waits: false,
            play_warm: None,
            held: None,
            photo: None,
            pictures: Pictures::default(),
            photo_asked: Vec::with_capacity(4),
            taking_picture: false,
            settling_after_photo: 0,
        })
    }

    /// Draws the menus and the HUD, in a frame with no window, as `display` would show them: a capture's
    /// stand-in for a phone's or a desktop's screen (M4 S5). A window's frames follow the window instead.
    pub fn stand_for(&mut self, display: OffscreenDisplay) {
        self.offscreen = display;
        if let Some(menus) = &mut self.menus {
            menus.set_display_scale(display.scale);
        }
        if let Some(hud) = &mut self.shown.hud {
            hud.stand_for(display);
        }
    }

    /// The show a game's flow decides (M3 G1): see the [module docs](self).
    #[must_use]
    pub fn with_game(mut self, game: Game) -> Self {
        self.game = Some(game);
        self
    }

    /// The show a game's `content` makes with `settings`, and the run it stands first: the flow the content
    /// names over its runs as `setup` says, or, where it names none, the arena's fight alone, played as
    /// `setup`'s script says.
    pub fn from_content(
        content: &ContentFs,
        settings: PlayerSettings,
        setup: GameSetup,
    ) -> Result<(Self, CombatOption), AppInitError> {
        let read = |path: &str| content.read(path).map_err(|error| error_chain(&error));
        let (documents, screens, flow) = read_documents(&read).map_err(AppInitError::msg)?;
        let mut show = Self::new(documents, screens, settings)?;
        show.notice_source = Some(content.clone());
        let Some(flow) = flow else {
            return Ok((show, CombatOption::Fight { script: setup.script, party: false }));
        };
        let game =
            Game::new(flow, setup).map_err(|error| AppInitError::msg(format!("the game's flow: {error}")))?;
        let mut show = show.with_game(game);
        let first = show.opening_run().ok_or_else(|| AppInitError::msg("a game with no run to stand"))?;
        Ok((show, first))
    }

    /// The game's flow, if this is a game's show.
    #[must_use]
    pub fn game(&self) -> Option<&Game> {
        self.game.as_ref()
    }

    /// Keeps in the game's save that the playable kind `kind` wears `look` (M6 W19): [`Game::wear`], where
    /// this is a game's show.
    pub fn keep_look(&mut self, kind: AssetId, look: Option<AssetId>) {
        if let Some(game) = &mut self.game {
            game.wear(kind, look);
        }
    }

    /// The score's phase the game's flow asks for, where it has a say (M3 G1): at the title, in a defeat and
    /// in a win. Elsewhere, and with no game, the fight's encounters choose it.
    #[must_use]
    pub fn music_phase(&self) -> Option<&str> {
        self.game.as_ref()?.flow().music_phase()
    }

    /// What the fight's cues ask of an app's audio this frame, with the score's phase the flow's where it has a
    /// say ([`Self::music_phase`]) and the open conversation's voice, held by a pause (M5 C6), with `scene`'s ground:
    /// what the app's audio takes after the frame's steps.
    #[must_use]
    pub fn cue_sounds<'a>(&'a self, scene: &'a Scene) -> CueSounds<'a> {
        let mut sounds = self.shown.fight.cue_sounds(self.controls.is_paused(), scene);
        if let Some(phase) = self.music_phase() {
            sounds.music_phase = Some(phase);
        }
        sounds
    }

    /// What the app's audio heard this frame, after it took [`Self::cue_sounds`]: the voice's mouth, for the
    /// fighters' faces (M5 C6), and the fight's lines it started, for how long their captions stay (M6 U14).
    pub fn hear(&mut self, heard: Heard<'_>) {
        self.shown.fight.hear(heard);
    }

    /// The run a game stands first, behind its title: what [`Self::stand`] takes. Nothing for a show with no
    /// game, whose fight is its caller's to choose.
    pub fn opening_run(&mut self) -> Option<CombatOption> {
        self.game.as_mut().map(Game::first_run)
    }

    /// Shows the photosensitivity notice over the title, if the player hasn't read it and the game has one
    /// (M4 A3): what a launch with a player at it does once the show stands. A run nobody's playing, a capture
    /// or a script, doesn't. Its row marks it read in the settings, which [`Self::take_changed_settings`] then
    /// hands over to be kept, so it shows once. Whether it opened.
    pub fn offer_flash_notice(&mut self) -> bool {
        let Some(menus) = &mut self.menus else { return false };
        if menus.settings().flash_notice_read || menus.screens().place(MenuScreen::NOTICE).is_none() {
            return false;
        }
        menus.open(MenuScreen::NOTICE);
        true
    }

    /// What the player chose, as a run nobody's playing chooses it (`--new-game`, `--continue`): as a menu's
    /// row would. A show with no game opens its fight for either.
    pub fn choose(&mut self, command: FlowCommand) {
        if self.game.is_none() {
            if matches!(command, FlowCommand::NewGame | FlowCommand::Continue) {
                self.open_fight();
            }
            return;
        }
        self.command_game(command);
        self.follow_flow();
    }

    /// A launch argument must start the requested run. Only an interactive player can choose
    /// to play without saving when their profile cannot be used.
    pub fn choose_unattended(&mut self, command: FlowCommand) -> Result<(), AppInitError> {
        if let Some(game) = &self.game {
            let status = game.save_status();
            if command == FlowCommand::Continue && !game.flow().can_continue() {
                if status == crate::game::SaveStatus::Ready {
                    return Err(AppInitError::msg("--continue: no save found"));
                }
                return Err(AppInitError::msg(format!("--continue: no compatible save ({status:?})")));
            }
            if command == FlowCommand::NewGame && status.temporary() {
                return Err(AppInitError::msg(format!("--new-game: saving unavailable ({status:?})")));
            }
        }
        self.choose(command);
        Ok(())
    }

    /// An unattended launch has no player at the title to retry a failed restart.
    pub fn check_restart(&self) -> Result<(), AppInitError> {
        if self.game().is_some_and(|game| game.flow().state() == FlowState::Retry) {
            return Err(AppInitError::msg("could not start the requested run"));
        }
        Ok(())
    }

    /// Ends what's playing: the run, writing its file if it keeps one, and the game's save, waiting for its
    /// writes. What a quit calls.
    pub fn finish(&mut self) -> Result<(), String> {
        if let Some(game) = &mut self.game {
            game.finish();
        }
        self.pictures.poll(true);
        keep_ended_run(&mut self.ended_runs, self.shown.fight.combat.as_ref());
        self.shown.fight.finish()?;
        if self.game().is_some_and(|game| game.save_status() == crate::game::SaveStatus::Failed) {
            return Err("the latest progress could not be saved".into());
        }
        Ok(())
    }

    /// Puts the mark on the pause (M4 F1), for a playtest's session to hear through [`Self::take_mark`]. Before
    /// [`Self::stand`], which makes the menus.
    pub fn offer_marks(&mut self) {
        self.setup.can_mark = true;
    }

    /// Labels the build's version on the title (0.1.0): `label` is
    /// [`BuildVersion::label`](game_ui::version::BuildVersion::label) for the app's build, or a fixed one a
    /// golden pins. With none the title shows no version. Before [`Self::stand`], which makes the menus.
    pub fn show_version(&mut self, label: String) {
        self.setup.version = label;
    }

    /// The bytes the player has to free for the boot's update, if the disk had no room for it
    /// ([`BootReport::room_short`](crate::boot::BootReport::room_short)): the title says so wherever the save has
    /// nothing to say. A show stood on a new device is told again.
    pub fn set_room_short(&mut self, bytes: Option<u64>) {
        self.room_short = bytes;
    }

    /// Whether the pause's mark was chosen since this last asked. The run is where it was marked: the pause
    /// held its steps, and the mark resumes it only as this frame's menus end.
    pub fn take_mark(&mut self) -> bool {
        std::mem::take(&mut self.mark_asked)
    }

    /// The look the wardrobe's rows last asked the character to wear since this last asked (M6 W19), by its
    /// place in the kind's list of looks, from 1, or 0 for its own: for whoever holds the stage to wear
    /// ([`sapphire_stage::Stage::wear`]) and the game to keep ([`Game::wear`]).
    pub fn take_wear(&mut self) -> Option<u8> {
        self.wear_asked.take()
    }

    /// Whether the player confirmed the settings' delete of the voice language's pack since this last asked (M6
    /// U13b): for whoever holds the install to delete, the stage letting go of it first.
    pub fn take_delete_voices(&mut self) -> bool {
        std::mem::take(&mut self.delete_voices_asked)
    }

    /// Whether the player pressed the settings' fetch of the voice language's pack since this last asked (M6
    /// U13b): the confirm, or the retry after a fetch failed, for whoever holds the install.
    pub fn take_fetch_voices(&mut self) -> bool {
        std::mem::take(&mut self.fetch_voices_asked)
    }

    /// What the install has of the voice language's pack (M6 U13b), for the settings to show beside its row. It
    /// allocates nothing, so a frame can say it.
    pub fn set_voice_pack(&mut self, pack: game_ui::menus::VoicePack) {
        if let Some(menus) = &mut self.menus {
            menus.set_voice_pack(pack);
        }
    }

    /// Keeps each run's file and checksums as it ends, from now on, for [`Self::take_ended_runs`]: a run
    /// another replaces under the wipe, and the one a quit or a lost device ends ([`Self::finish`]).
    pub fn keep_ended_runs(&mut self) {
        self.ended_runs.get_or_insert_with(Vec::new);
    }

    /// The runs that ended since this last asked, oldest first, once [`Self::keep_ended_runs`] has asked.
    pub fn take_ended_runs(&mut self) -> Vec<RunSoFar> {
        self.ended_runs.as_mut().map(std::mem::take).unwrap_or_default()
    }

    /// Whether someone's playing the run that's open: past the title, and not a script or a replay.
    #[must_use]
    pub fn is_played(&self) -> bool {
        // Between a restart's two runs, the one that's about to stand.
        let next = match &self.run_standing {
            Some(RunStanding::Ending(next) | RunStanding::Standing(next)) => Some(&**next),
            _ => None,
        };
        self.fight_open && self.shown.fight.combat.as_ref().or(next).is_some_and(Combat::is_played)
    }

    /// Whether the run holds a desktop's pointer: the mouse turns its camera, which a cursor reaching the
    /// screen's edge would stop. A pause gives it back, and so do a cutscene while the HUD offers its skip and
    /// a conversation, whose answers a click chooses.
    #[must_use]
    pub fn holds_pointer(&self) -> bool {
        self.is_played()
            && !self.controls.is_paused()
            && !self.offers_skip
            && !self.shown.fight.dialogue.is_open()
    }

    /// The app is leaving the foreground (spec §6.5), and a phone may never bring it back (M4 S6). A run
    /// someone's playing pauses, so the return lands on the pause's screen, which is the "tap to continue": the
    /// steps stop, as any pause stops them, and no clock is scaled. Then what's on its way to disk gets there: a
    /// run that keeps a file writes it as far as it's got, and the save's writes finish. What isn't played
    /// steps on when it's back.
    pub fn leave_foreground(&mut self) {
        if self.is_played() {
            self.controls.set_paused(true);
            self.pause_flow();
            self.follow_pause();
            tracing::info!(target: LOG_TARGET, "the run waits at the pause for the player's return");
        }
        if let Some(combat) = &mut self.shown.fight.combat {
            combat.keep_so_far();
        }
        if let Some(game) = &mut self.game {
            game.finish();
        }
        self.pictures.poll(true);
    }

    /// Ends the show for another stood in its place, as on a new device after a lost one (M4 S6): the run's
    /// file and the save are written, as a quit writes them, and what's returned says where the next show
    /// takes the game back to ([`Self::reload_from`]).
    pub fn end_for_reload(&mut self) -> Reload {
        let settings = self.settings().clone();
        // Left for the title, the run is over, though it stays open until the wipe covers it.
        let leaving = self.game().is_some_and(|game| {
            matches!(game.flow().state(), FlowState::Restarting { then: After::Title, .. })
        });
        // A second loss during warm-up still belongs to the first run. A newer title choice
        // replaces the held reload just as it would in play_ready.
        let mut reload = match self.held.take() {
            Some(HeldPlay::Reload(held)) => Reload { settings, ..*held },
            held => Reload {
                settings,
                unsaved: None,
                run: self.fight_open && !leaving,
                played: self.is_played(),
                notice: self.menus().is_some_and(|menus| menus.is_open(MenuScreen::NOTICE)),
                picture: Saved::None,
                publishing: None,
                pending: match held {
                    Some(HeldPlay::Command(command)) => Some(command),
                    Some(HeldPlay::OpenFight) => Some(FlowCommand::Continue),
                    _ => None,
                },
            },
        };
        if let Err(error) = self.finish() {
            tracing::warn!(target: LOG_TARGET, %error, "the run didn't end well");
        }
        // After the save's last try at the disk.
        reload.unsaved = self.game.as_ref().and_then(Game::unsaved).map(Box::new);
        reload.picture = self.pictures.saved;
        reload.publishing = self.pictures.publishing.clone();
        reload
    }

    /// Takes the game back where the show [`Self::end_for_reload`] ended was, once this one's stood: where a
    /// run was open, past the title as its continue goes, to the save, or to the fight's start where the
    /// content names no flow. Playback starts again from its file. A player returns to the pause.
    pub fn reload_from(&mut self, reload: &Reload) {
        self.pictures.saved = reload.picture;
        self.pictures.publishing = reload.publishing.clone();
        if let Some(command) = reload.pending {
            self.choose(command);
            return;
        }
        if !reload.run {
            if reload.notice {
                self.offer_flash_notice();
            }
            return;
        }
        if self.play_waits {
            self.held = Some(HeldPlay::Reload(Box::new(reload.clone())));
            return;
        }
        // A replay starts at its own title with no save, just as it did on the first device.
        let replay = self.game.as_ref().is_some_and(Game::is_playback);
        self.choose(if replay { FlowCommand::NewGame } else { FlowCommand::Continue });
        if reload.played && self.is_played() {
            self.controls.set_paused(true);
            self.pause_flow();
            self.follow_pause();
        }
        tracing::info!(target: LOG_TARGET, paused = self.controls.is_paused(), "the game is back where it was saved");
    }

    /// The player's current choices, available even before the first renderer and menus are built.
    #[must_use]
    pub fn settings(&self) -> &PlayerSettings {
        self.menus().map_or(&self.setup.settings, GameMenus::settings)
    }

    /// The menus, from [`Self::stand`] on.
    #[must_use]
    pub fn menus(&self) -> Option<&GameMenus> {
        self.menus.as_deref()
    }

    /// Warms `inventory` up off the frame while the title shows ([`Content::warm_after_load`]), and holds play
    /// until it's built (M4 C7): what the boot leaves for after its screen, which nothing on the title should
    /// draw through, since nothing there moves. It's asked for once the title's first frame is drawn, which is
    /// the stage's first on the GPU and slow enough alone (about 28 ms of 33 on Desktop-High, cold): asked on it,
    /// the compiles made it 32 to 44. A new game or a continue chosen meanwhile, from the title's rows or by
    /// [`Self::choose`], is held, and taken on the first frame it's built; so are [`Self::open_fight`] and
    /// [`Self::reload_from`]. The last one asked is the one taken.
    pub fn warm_before_play(&mut self, inventory: PipelineInventory) {
        self.play_warm = Some(Box::new(inventory));
        self.play_waits = true;
    }

    /// Whether play waits for what [`Self::warm_before_play`] asked for.
    #[must_use]
    pub fn play_waits(&self) -> bool {
        self.play_waits
    }

    /// Play stops waiting once what [`Self::warm_before_play`] asked for is built, and the command it held is
    /// taken.
    fn follow_warm_up(&mut self, content: &mut Content) {
        if let Some(inventory) = self.play_warm.take() {
            // The title's first frame, whose content update came before this: the next asks, once it's drawn.
            content.warm_after_load(*inventory);
        } else if self.play_waits && !content.warms_after_load() {
            self.play_ready();
        }
    }

    /// What [`Self::warm_before_play`] asked for is built: play waits no longer, and what was held is taken.
    fn play_ready(&mut self) {
        self.play_waits = false;
        let Some(held) = self.held.take() else { return };
        tracing::info!(target: LOG_TARGET, "what the title held is taken: what play draws through is warm");
        match held {
            HeldPlay::Command(command) => self.choose(command),
            HeldPlay::OpenFight => self.open_fight(),
            HeldPlay::Reload(reload) => self.reload_from(&reload),
        }
    }

    /// A command for the flow, and what it asks of the show.
    fn command_game(&mut self, command: FlowCommand) {
        let Some(game) = &mut self.game else { return };
        if self.play_waits && matches!(command, FlowCommand::NewGame | FlowCommand::Continue) {
            // Nothing that plays may begin before what it draws through is built (`warm_before_play`).
            self.held = Some(HeldPlay::Command(command));
            return;
        }
        match game.command(command) {
            Some(FlowAction::SkipTimeline) => {
                self.shown.fight.skip_timeline();
                // What's pressed since the cutscene's last step would be the fight's first.
                self.controls.forget_presses();
            }
            Some(FlowAction::Exit) => self.left = true,
            _ => {}
        }
        if command == FlowCommand::ToTitle {
            // The pause that asked for it closes as the wipe covers, and nothing steps meanwhile.
            self.controls.set_paused(false);
        }
    }

    /// The screens as the flow has them: the title while it's up, or covered on its way, and the HUD while a
    /// run plays. What's under a wipe that's covering stays as it was.
    fn follow_flow(&mut self) {
        let Some(game) = &self.game else { return };
        self.offers_skip = game.flow().can_skip();
        let title = match game.flow().state() {
            FlowState::Title { .. }
            | FlowState::Retry
            | FlowState::Restarting { then: After::Title, covered: true, .. } => true,
            FlowState::Restarting { covered: false, .. } => return,
            _ => false,
        };
        match (title, self.fight_open) {
            (true, true) => self.back_to_title(),
            (false, false) => self.open_fight(),
            _ => {}
        }
        if let (Some(game), Some(menus)) = (&self.game, &mut self.menus) {
            show_title(game.flow(), menus);
            if let Some(model) = menus.model_mut::<HudModel>(MenuScreen::HUD) {
                show_hud(game.flow(), model);
            }
            let retry = game.flow().state() == FlowState::Retry;
            show_save(game.save_status(), retry, self.room_short, menus);
        }
    }

    /// The pause, whoever asked for it, reaches the flow, which holds what it paused.
    fn pause_flow(&mut self) {
        let Some(game) = &self.game else { return };
        // A pause on its way out is over, as far as the flow goes: its screen has closed.
        let paused = self.controls.is_paused() && !self.controls.is_resuming();
        let state = game.flow().state();
        // A fall and a win pause too, so the pause's rows (the title, a quit) mean what they say there.
        let command = match state {
            FlowState::Paused { .. } if !paused => FlowCommand::Resume,
            FlowState::Paused { .. }
            | FlowState::Title { .. }
            | FlowState::Retry
            | FlowState::Restarting { .. } => return,
            _ if paused => FlowCommand::Pause,
            _ => return,
        };
        self.command_game(command);
    }

    /// After a step of the run: the flow's beats and save. A dialogue a beat opens opens on the fight's
    /// runner, and the flow waits in it until the runner says it ended ([`Self::follow_dialogue_end`]). One
    /// the run can't open has ended at once, so the flow goes on. A replay opens none: it applies what the
    /// conversation chose by itself, between the same two steps it was chosen between (M3 G1c).
    fn follow_game_step(&mut self) {
        let (Some(game), Some(combat)) = (&mut self.game, &mut self.shown.fight.combat) else { return };
        let placed = times_placed(combat);
        let opened = game.after_step(combat);
        if times_placed(combat) != placed {
            // A beat stood the player at its checkpoint, where the run has read nothing yet: what's held would
            // be a press once the beat's cutscene is over.
            self.controls.let_go();
        }
        let Some(asset) = opened else { return };
        if combat.is_replay() {
            game.command(FlowCommand::DialogueEnded);
            return;
        }
        let opened = match game.dialogue_of(asset) {
            Some(id) => {
                self.shown.fight.dialogue.open(id, combat).map(|()| id).map_err(|error| error.to_string())
            }
            None => Err("the run loads no such dialogue".to_owned()),
        };
        match opened {
            Ok(id) => {
                game.save(combat.simulation());
                self.beat_dialogue = Some(id);
            }
            Err(error) => {
                tracing::warn!(target: LOG_TARGET, %asset, %error, "a beat's dialogue didn't open");
                game.command(FlowCommand::DialogueEnded);
            }
        }
    }

    /// Whether this step of the run waits: for the flow, a cutscene, a trip or a conversation. One that does
    /// forgets what's been pressed: that was at what holds it, not meant for the run it gives way to. What's
    /// held goes on through a cutscene or a trip, and not into another run, which would read it as a press, nor
    /// through a move's cinematic, whose steps run and read nothing, nor to a checkpoint a beat stands the player
    /// at ([`Self::follow_game_step`]).
    fn holds_step(&mut self) -> bool {
        let runs = self.game.as_ref().map_or(!self.on_title(), |game| game.flow().runs_steps());
        if !runs {
            self.controls.let_go();
            self.shown.fight.show.draw_latest();
            return true;
        }
        let holds = self.shown.fight.holds_step();
        if holds {
            self.controls.forget_presses();
        } else if self.shown.fight.starts_holding_input() {
            self.controls.let_go();
        }
        holds
    }

    /// After a step: the conversation whose trigger fired opens, if one's waiting. It waits while the flow has
    /// anything else up, as a cutscene the same trigger's encounter began or a fall: over those it would hold
    /// the steps they run on. The runner isn't asked until play goes on, and still has the trigger due then.
    fn follow_triggers(&mut self) {
        if self.game.as_ref().is_some_and(|game| game.flow().state() != FlowState::Playing) {
            return;
        }
        let fight = &mut self.shown.fight;
        let Some(combat) = &mut fight.combat else { return };
        match fight.dialogue.follow(combat) {
            Ok(Some(_)) => {
                if let Some(game) = &mut self.game {
                    game.save(combat.simulation());
                }
            }
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(target: LOG_TARGET, %error, "a trigger's conversation didn't open")
            }
        }
    }

    /// A conversation a beat opened that's ended, as the fight's runner says once: the flow goes on from it.
    /// One a trigger opened is the fight's own, and says nothing to the flow. A show with no game leaves the
    /// end for [`Self::take_dialogue_ended`].
    fn follow_dialogue_end(&mut self) {
        let Some(game) = &mut self.game else { return };
        let Some(ended) = self.shown.fight.dialogue.take_ended() else { return };
        if self.beat_dialogue.take_if(|&mut id| id == ended.dialogue).is_some() {
            game.command(FlowCommand::DialogueEnded);
        }
    }

    /// Where the wipe stands, for the flow: once it covers a restart, the run the flow asks for stands, in
    /// place of the one there, and the screens follow. While a zone trip's under way the wipe is the trip's,
    /// and the flow waits for it to end: a run stood under a trip's wipe would be carried through the rest of
    /// the trip.
    fn stand_asked_run(&mut self, scene: &mut Scene, content: &mut Content) {
        if let Some(standing) = self.run_standing.take() {
            self.stand_run_part(standing, scene, content);
            self.follow_flow();
            return;
        }
        let Some(game) = &mut self.game else { return };
        let (covered, clear) = match &self.shown.wipe {
            _ if self.shown.fight.show.trip_phase().is_some() => (false, false),
            Some(wipe) => (wipe.covered(), wipe.clear()),
            None => (true, true),
        };
        let Some(option) = game.wipe(covered, clear) else {
            self.follow_flow();
            return;
        };
        self.run_standing =
            Some(RunStanding::Preparing(self.shown.fight.prepare_run_off_frame(&option, true)));
        self.follow_flow();
    }

    /// Takes the restart's run a part on, under the held wipe ([`RunStanding`]).
    fn stand_run_part(&mut self, standing: RunStanding, scene: &mut Scene, content: &mut Content) {
        let fight = &mut self.shown.fight;
        let next = match standing {
            RunStanding::Preparing(mut next) => match next.poll(fight, move || Ok(content)) {
                Ok(Some(combat)) => fight
                    .dialogue
                    .check_restart(combat.simulation())
                    .map(|()| Some(RunStanding::Ending(combat))),
                Ok(None) => Ok(Some(RunStanding::Preparing(next))),
                Err(error) => Err(error),
            },
            RunStanding::Ending(combat) => {
                keep_ended_run(&mut self.ended_runs, fight.combat.as_ref());
                fight.end_run(scene);
                Ok(Some(RunStanding::Standing(combat)))
            }
            RunStanding::Standing(combat) => {
                fight.start_checked_run(*combat, scene, content).map(|followed| {
                    self.beat_dialogue = None;
                    self.shown.hear(followed);
                    tracing::info!(target: LOG_TARGET, "a run stands");
                    None
                })
            }
        };
        match next {
            Ok(next) => self.run_standing = next,
            Err(error) => self.run_didnt_stand(&error),
        }
    }

    /// The run the flow asked for can't stand: the title comes back, to try again from.
    fn run_didnt_stand(&mut self, error: &str) {
        tracing::error!(target: LOG_TARGET, %error, "the run didn't stand");
        // What the old run had open is over with it, and nothing on the title could answer it.
        self.shown.fight.dialogue.abandon();
        self.beat_dialogue = None;
        if let Some(game) = &mut self.game {
            game.stand_failed();
        }
    }

    /// Stands the fight, which waits at the title until [`Self::open_fight`], and loads the menus, with what they
    /// may draw built, so their first frame builds nothing: a load that blocks, as a capture's or a test's.
    pub fn stand(
        &mut self,
        combat: Combat,
        scene: &mut Scene,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &GpuContext,
        tier: TierId,
    ) -> Result<(), AppInitError> {
        self.stand_unwarmed(combat, scene, content, renderer, gpu, tier)?;
        // The menus' and the HUD's interface with it, though neither's drawn yet.
        scene.prewarm(&*self, renderer);
        let builds = renderer.stats().pipelines;
        tracing::info!(
            target: LOG_TARGET,
            prewarmed = builds.prewarmed,
            first_use = builds.first_use_builds,
            "what the game may draw is built"
        );
        Ok(())
    }

    /// [`Self::stand`], leaving what the stood show declares ([`Scene::declared_pipelines`]) for the caller to
    /// warm: the boot's, which warms it off the frame while its screen draws (M4 H2).
    pub fn stand_unwarmed(
        &mut self,
        combat: Combat,
        scene: &mut Scene,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &GpuContext,
        tier: TierId,
    ) -> Result<(), AppInitError> {
        self.stand_fight(combat, scene, content, renderer, gpu, tier)?;
        self.stand_screens(content, renderer, gpu, tier)
    }

    /// [`Self::stand_unwarmed`]'s first half: the fight, `combat`, and the zone around where it starts. A boot
    /// stands the halves on two frames (M4 H2).
    pub fn stand_fight(
        &mut self,
        combat: Combat,
        scene: &mut Scene,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &GpuContext,
        tier: TierId,
    ) -> Result<(), AppInitError> {
        let followed = self.shown.fight.stand_prepared(combat, scene, content, renderer, gpu, tier)?;
        self.shown.hear(followed);
        Ok(())
    }

    /// [`Self::stand_fight`] a part a frame, as a boot stands it, so that no frame of its screen holds all of it
    /// (M4 H4, [`FightStand`]). True once it's stood.
    pub fn stand_fight_part(
        &mut self,
        stand: &mut FightStand,
        scene: &mut Scene,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<bool, AppInitError> {
        let Some(followed) = self.shown.fight.stand_part(stand, scene, content, renderer, gpu)? else {
            return Ok(false);
        };
        self.shown.hear(followed);
        Ok(true)
    }

    /// [`Self::stand_unwarmed`]'s second half, after [`Self::stand_fight`]: the menus, on the title, and the
    /// wipe over the fight's trips and the game's restarts.
    pub fn stand_screens(
        &mut self,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &GpuContext,
        tier: TierId,
    ) -> Result<(), AppInitError> {
        let assets = content.load_screens(&self.setup.screens.ids(), renderer, gpu)?;
        let mut menus = GameMenus::new(assets, self.atlas.clone(), self.setup.clone())
            .map_err(|error| AppInitError::msg(format!("the menus: {error}")))?;
        if let Some(source) = &self.notice_source {
            menus.set_notice_source(source.clone());
        }
        menus.open(MenuScreen::TITLE);
        menus.set_display_scale(self.offscreen.scale);
        self.menus = Some(Box::new(menus));
        self.follow_flow();
        self.follow_presentation();
        // A fight that goes between zones covers each trip's load (M3 W4), from the one atlas.
        let trips = game_ui::wipe::cover_trips(
            &mut self.shown,
            Some(self.atlas.clone()),
            content,
            renderer,
            gpu,
            tier,
        )?;
        // A game's restarts cover theirs with the same wipe (M3 G1).
        if self.game.is_some() && !trips {
            self.shown.wipe_trips(ZoneWipe::load(self.atlas.clone(), content, renderer, gpu)?);
        }
        Ok(())
    }

    /// The weather photo mode may lay over every zone (M6 W18, V5), where the game's screens hold it: wet surfaces and
    /// a cover, wherever it opens. Read from the screens' document, so a boot says it with the packs before the
    /// screens load ([`Content::expect_weather`]), and the environment's and foliage's twins for those weathers build
    /// in the packs' warm-up with the surfaces they twin, not in the declared step after it (M6 Z1d). The show's own
    /// declaration ([`SceneShow::declare_pipelines`]) still says them, behind it.
    #[must_use]
    pub fn laid_weather(&self) -> LaidWeather {
        let photo = self.setup.screens.screens.iter().any(|screen| screen.model == ScreenModel::Photo);
        LaidWeather { storms: false, covers: photo, wet: photo }
    }

    /// The language the player reads, as their settings say: what the boot's screen shows (M4 H2).
    #[must_use]
    pub fn language(&self) -> &str {
        self.setup.settings.known_language()
    }

    /// Says so when a frame has built a pipeline the load didn't, naming it: exit test 7's count, which should
    /// stay 0 from the title through the fight. Call it after a frame.
    pub fn say_first_uses(&mut self, renderer: &Renderer) {
        let first_uses = renderer.stats().pipelines.first_use_builds;
        if first_uses != self.first_uses {
            self.first_uses = first_uses;
            let report = renderer.first_use_report();
            tracing::warn!(target: LOG_TARGET, first_uses, %report, "a frame built what the load didn't");
        }
    }

    /// Whether the title's up: nothing plays while it is. A game's screens follow its flow, so it's up while the
    /// flow's there, and while a wipe covers the way to it.
    pub const fn on_title(&self) -> bool {
        !self.fight_open
    }

    /// Whether photo mode's screen is up and isn't on its way out (M6 W18).
    #[must_use]
    pub fn shows_photo_mode(&self) -> bool {
        self.fight_open && self.menus.as_deref().is_some_and(|menus| menus.shows(ScreenModel::Photo))
    }

    /// Photo mode has just closed: the pause holds its picture again after [`crate::photo::PICTURE_FRAMES`]
    /// more frames ([`Self::settle_after_photo`]).
    pub(crate) const fn left_photo_mode(&mut self) {
        self.settling_after_photo = crate::photo::PICTURE_FRAMES;
    }

    /// One frame of the settle after photo mode closes, counted once a frame by `follow_photo`.
    pub(crate) const fn settle_after_photo(&mut self) {
        self.settling_after_photo = self.settling_after_photo.saturating_sub(1);
    }

    /// Photo mode, while it's open: what it has chosen, and what came of its last picture.
    #[must_use]
    pub fn photo_mode(&self) -> Option<&PhotoMode> {
        self.photo.as_deref()
    }

    /// Opens photo mode over the fight, as the pause's row would: the fight pauses, and the pause stands under
    /// it for its back to return to. Nothing on the title, or with no photo mode among the game's screens.
    pub fn open_photo_mode(&mut self) {
        if !self.fight_open || self.shows_photo_mode() {
            return;
        }
        self.controls.set_paused(true);
        let Some(menus) = self.menus.as_deref_mut() else { return };
        if !menus.is_open(MenuScreen::PAUSE) {
            menus.open(MenuScreen::PAUSE);
        }
        menus.open_showing(ScreenModel::Photo);
    }

    /// Asks photo mode for `ask`, as its screen's row does: done by the next `follow_photo`.
    pub fn ask_photo(&mut self, ask: PhotoAsk) {
        self.photo_asked.push(ask);
    }

    /// Takes photo mode's screen out, as its back does, leaving the pause under it: the next `follow_photo`
    /// puts the stage back as photo mode found it.
    pub fn close_photo_mode(&mut self) {
        if let Some(menus) = self.menus.as_deref_mut() {
            menus.close_showing(ScreenModel::Photo);
        }
    }

    /// Photo mode's choices and its last picture, on its screen.
    pub(crate) fn show_photo_choices(&mut self) {
        let (Some(photo), Some(menus)) = (self.photo.as_deref(), self.menus.as_deref_mut()) else { return };
        let (choices, saved) = (photo.choices(), photo.saved());
        menus.visit_models(|model: &mut PhotoModel| {
            choices.show(model);
            PhotoModel::show(&mut model.saved, "saved", saved.name());
        });
    }

    /// Whether a quality tier may change now (M4 T3): at the title, at a pause, or while a wipe covers the
    /// screen, when nothing a player is fighting moves on it. Never in a fight's frames: the change cuts the
    /// camera's history and the shadows' caches.
    #[must_use]
    pub fn holds_still(&self) -> bool {
        self.on_title()
            || self.controls.is_paused()
            || self.shown.wipe.as_ref().is_some_and(ZoneWipe::covered)
    }

    /// The title's new game: the fight from its start, over again if it's been played.
    fn new_game(&mut self) {
        if self.fight_begun
            && let Some(combat) = self.shown.fight.combat.as_mut()
        {
            combat.restart();
        }
        self.open_fight();
    }

    /// The pause's way back: the title over the fight, which stands where it was for a continue to go on with.
    fn back_to_title(&mut self) {
        if !self.fight_open {
            return;
        }
        self.fight_open = false;
        self.controls.set_paused(false);
        self.shown.hud = None;
        if let Some(menus) = &mut self.menus {
            menus.close_all();
            menus.close(MenuScreen::HUD);
            menus.set_can_continue(true);
            menus.open(MenuScreen::TITLE);
        }
        tracing::info!(target: LOG_TARGET, "back to the title");
    }

    /// The title goes and the fight begins, with its HUD on, in the player's size.
    pub fn open_fight(&mut self) {
        if self.fight_open {
            return;
        }
        if self.play_waits {
            // As a game's new game or continue is held (`command_game`).
            self.held = Some(HeldPlay::OpenFight);
            return;
        }
        self.fight_open = true;
        self.fight_begun = true;
        let scale = self.menus.as_ref().map_or(1.0, |menus| menus.settings().scale());
        let options = HudOptions { mode: HudMode::Live, scale, ..HudOptions::default() };
        let mut hud = FightHud::for_fight_with_atlas(options, self.atlas.clone());
        hud.set_design(self.shown.fight.documents.hud);
        hud.stand_for(self.offscreen);
        self.shown.hud = Some(hud);
        self.follow_presentation();
        if let Some(menus) = &mut self.menus {
            menus.close(MenuScreen::TITLE);
            menus.open_under(MenuScreen::HUD);
        }
        tracing::info!(target: LOG_TARGET, "the fight opens");
    }

    /// A platform event for the game. The menus hear them all, and a press with a menu up, or on the HUD's
    /// pause, goes no further, so it doesn't also swing; nor does what the mouse does while the HUD offers a
    /// skip. Then the HUD's zones take what lands on them, which with a menu up is only what's left of the
    /// fingers they hold, and the bindings the rest.
    pub fn handle_event(&mut self, event: &Event) {
        let modal = !self.fight_open || self.menus.as_deref().is_some_and(GameMenus::is_modal);
        // Ownership is decided on arrival. A confirm in this very batch may open the fight before
        // the combat bindings see a trigger or a stick that was moved on the menu.
        self.controls.set_modal(modal);
        if let Some(menus) = &mut self.menus {
            menus.handle_event(event);
            let on_hud = matches!(event, Event::Touch(touch) if touch.phase == TouchPhase::Down
                && menus.hud_takes(Vec2::new(touch.x, touch.y)));
            if on_hud {
                return;
            }
        }
        if modal && is_press(event) {
            return;
        }
        // The pointer's free for the skip, so the mouse is the menus' alone: its motion is the cursor's, and a
        // click on the skip would swing on the step after. A button that was down already is still let go.
        let mouse = match event {
            Event::MouseMotion(_) => true,
            Event::MouseButton(button) => button.down,
            _ => false,
        };
        if self.offers_skip && mouse {
            return;
        }
        if !self.shown.hud.as_mut().is_some_and(|hud| hud.handle_event(event)) {
            self.controls.handle_event(event);
        }
        // The app can switch to the pause right after this callback. Judge everything through the loss
        // (including SDL's synthetic releases) while the fight still owns the bindings. A background
        // pause also opens its screen immediately, so the HUD must have consumed its input by then.
        if self.fight_open
            && !self.controls.is_paused()
            && matches!(
                event,
                Event::Window { event: WindowEvent::FocusLost, .. }
                    | Event::Lifecycle { event: LifecycleEvent::WillEnterBackground, .. }
            )
        {
            let at = event.timestamp();
            if let Some(menus) = self.menus.as_mut().filter(|menus| !menus.is_modal()) {
                menus.update(at);
            }
            if let Some(touch) = self.shown.hud.as_mut().and_then(|hud| hud.touch_at_loss(at)) {
                self.controls.read_touch(touch, at);
            }
            self.controls.update(at);
        }
    }

    /// The menus' share of the frame's input, as of `now`, and what they asked: whether the player left.
    /// [`Self::read_input`] calls it; with no window, a run nobody's playing calls it alone.
    pub fn update_menus(&mut self, now: Timestamp) -> bool {
        let Some(menus) = &mut self.menus else { return false };
        menus.update(now);
        self.commands.extend(menus.take_commands());
        let mut left = false;
        for index in 0..self.commands.len() {
            let command = self.commands[index];
            match command {
                // The pause is the controls', which a game's flow follows (`pause_flow`).
                MenuCommand::Resume => self.controls.set_paused(false),
                // A playtest's, and the pause is over.
                MenuCommand::Mark => {
                    self.mark_asked = true;
                    self.controls.set_paused(false);
                }
                MenuCommand::Pause => self.controls.set_paused(true),
                MenuCommand::SettingsChanged => self.follow_settings(),
                MenuCommand::Wear(place) => self.wear_asked = Some(place),
                MenuCommand::Photo(ask) => self.photo_asked.push(ask),
                MenuCommand::DeleteVoices => self.delete_voices_asked = true,
                MenuCommand::FetchVoices => self.fetch_voices_asked = true,
                MenuCommand::VoicePack => {}
                command @ (MenuCommand::DialogueNext | MenuCommand::DialogueChose(_)) => {
                    let fight = &mut self.shown.fight;
                    if let Some(combat) = &mut fight.combat {
                        self.panel.hear(command, &mut fight.dialogue, combat);
                        // A choice or the line it opened can set flags while the next step is on hold.
                        if let Some(game) = &mut self.game {
                            game.save(combat.simulation());
                        }
                    }
                }
                // The rest is a game's flow's, where there's one.
                _ if self.game.is_some() => {
                    if let Some(command) = flow_command(command) {
                        self.command_game(command);
                    }
                }
                MenuCommand::NewGame => self.new_game(),
                MenuCommand::Continue => self.open_fight(),
                MenuCommand::ToTitle => self.back_to_title(),
                // The arena plays no cutscene a player may skip, and the menus keep the notice read.
                MenuCommand::Skip | MenuCommand::FlashNoticeRead => {}
                MenuCommand::Leave => left = true,
            }
        }
        self.commands.clear();
        self.follow_dialogue_end();
        self.pause_flow();
        self.follow_flow();
        left || std::mem::take(&mut self.left)
    }

    fn follow_settings(&mut self) {
        self.settings_changed = true;
        self.follow_presentation();
        self.follow_bindings();
    }

    /// The fight's bindings follow the player's (M4 A4): what they remapped, and the held actions they toggle.
    /// Only a change replaces them, since every binding starts afresh then. None of it reaches a run: a step
    /// reads the same `TickActions` whichever way they came.
    fn follow_bindings(&mut self) {
        let Some(menus) = &self.menus else { return };
        let wanted = menus.settings().bindings_over(&self.bindings);
        if *self.controls.input().bindings() == wanted {
            return;
        }
        let replaced = InputMap::new(wanted)
            .map_err(ControlsError::from)
            .and_then(|map| self.controls.replace_bindings(map));
        if let Err(error) = replaced {
            tracing::error!(target: LOG_TARGET, %error, "the player's bindings can't play: the fight's stay as they were");
        }
    }

    /// What of the player's settings the fight's presentation follows (M4 A2): its shakes and rumble, its
    /// screen effects, and the HUD's size and text. None of it reaches a run, whose share is
    /// [`give_the_run`]'s; the subtitles follow theirs as they're drawn.
    fn follow_presentation(&mut self) {
        let Some(menus) = &self.menus else { return };
        let settings = menus.settings();
        let show = &mut self.shown.fight.show;
        show.set_shake(settings.shake_share());
        show.set_effect_scale(settings.effect_scale());
        if let Some(hud) = &mut self.shown.hud {
            hud.set_scale(settings.scale());
            hud.set_text_scale(settings.text_size.scale());
        }
    }

    /// What the player's chosen, if they've changed it since this was last called: for the app to apply, and
    /// to keep.
    pub fn take_changed_settings(&mut self) -> Option<PlayerSettings> {
        if !std::mem::take(&mut self.settings_changed) {
            return None;
        }
        self.menus.as_ref().map(|menus| menus.settings().clone())
    }

    /// What the app's window is called in the player's language (M3 Z5b), once [`Self::stand`] has loaded the
    /// strings.
    #[must_use]
    pub fn window_title(&self) -> Option<&str> {
        self.menus.as_deref().map(GameMenus::window_title)
    }

    /// Opens the run's dialogue `id` between steps, as a game's flow or a script's beat asks: the panel comes
    /// up before the next frame draws, and the fight holds its steps until it closes.
    ///
    /// # Errors
    ///
    /// As `DialogueRunner::open`; and with no fight standing, as for a dialogue the run never loaded.
    pub fn open_dialogue(&mut self, id: DialogueId) -> Result<(), DialogueRunError> {
        let fight = &mut self.shown.fight;
        let combat = fight.combat.as_mut().ok_or(DialogueRunError::Unknown(id))?;
        fight.dialogue.open(id, combat)?;
        if let Some(game) = &mut self.game {
            game.save(combat.simulation());
        }
        Ok(())
    }

    /// The conversation that closed since this was last asked, once: what a game's flow goes on from.
    pub fn take_dialogue_ended(&mut self) -> Option<DialogueEnded> {
        self.shown.fight.dialogue.take_ended()
    }

    /// The pause's screen follows the pause, whoever asked for it: a key, the HUD's button, focus going. A
    /// conversation's panel is modal too, and stays: it isn't the pause's to close.
    fn follow_pause(&mut self) {
        let Some(menus) = self.menus.as_mut().filter(|_| self.fight_open) else { return };
        if self.panel.is_up() {
            return;
        }
        let paused = self.controls.is_paused() && !self.controls.is_resuming();
        if paused && !menus.is_modal() {
            menus.open(MenuScreen::PAUSE);
        } else if !paused && menus.is_modal() {
            menus.close_all();
        }
    }

    /// What the fight says, on the screens that show it.
    fn show_fight_on_menus(&mut self) {
        let Some(menus) = &mut self.menus else { return };
        let fight = &self.shown.fight;
        let values = fight.show.hud_values().map(|(values, _)| values);
        let foe_name = fight.show.foe_name();
        let touch = self.shown.hud.as_ref().is_some_and(FightHud::shows_controls);
        if let Some(model) = menus.model_mut::<HudModel>(MenuScreen::HUD) {
            model.touch = touch;
            model.follow_fight(values.as_ref(), foe_name);
            model.follow_names(fight.show.party_names());
            // A game's flow gives no objective, so its HUD shows none. With no game, the fight standing is the
            // arena's, whose objective is the document's own: its foe.
            model.has_objective = self.game.is_none();
        }
        let (health, names) = (fight.show.player_health(), fight.show.party_names());
        menus.visit_models(|model: &mut CharacterModel| {
            model.follow_name(names.map(|(on_field, _)| on_field));
            if let Some((hp, max_hp)) = health {
                model.hp = i32::try_from(hp).unwrap_or(i32::MAX);
                model.max_hp = i32::try_from(max_hp).unwrap_or(i32::MAX);
            }
        });
    }

    /// The frame's input as of `now`, in `window`: the menus' first, then the zones', since what they read
    /// reaches this frame's steps through the bindings, as a pad's does. Returns whether the player left.
    pub fn read_input(&mut self, window: &Window, desktop: bool, now: Timestamp) -> bool {
        if let Some(menus) = &mut self.menus {
            menus.follow_window(window);
        }
        let left = self.update_menus(now);
        let controls = &mut self.controls;
        controls.input_mut().set_points_per_coordinate(window.points_per_coordinate());
        if let Some(hud) = &mut self.shown.hud {
            let metrics = hud.metrics_of(window);
            hud.follow_devices(desktop, controls.input().active_gamepad().is_some());
            if let Some(touch) = hud.update(now, metrics) {
                controls.read_touch(touch, now);
            }
        }
        self.follow_input(now);
        left || self.controls.wants_to_leave()
    }

    /// What a frame does once its input's been read, a window's or a capture's, as of `now`: the controls, the
    /// pause and the flow, and the fight on the screens.
    pub fn follow_input(&mut self, now: Timestamp) {
        self.controls.update(now);
        self.pause_flow();
        self.follow_flow();
        self.follow_pause();
        self.controls.set_modal(!self.fight_open || self.menus.as_deref().is_some_and(GameMenus::is_modal));
        self.show_fight_on_menus();
    }

    /// This frame's fixed steps: none while paused, and no burst after. Takes where the camera looks, which
    /// is what they push along.
    pub fn advance(
        &mut self,
        scene: &Scene,
        driver: &mut FixedStepDriver,
        frame_time: Duration,
    ) -> FixedSteps {
        self.camera_yaw = self.shown.fight.show.camera_heading(scene);
        self.controls.advance(driver, frame_time)
    }

    /// The view's share of a frame `dt` real seconds after the last, on the real clock so it stays responsive
    /// in slow motion: nothing while paused, as the director's frame asks. Returns the seconds it moved by,
    /// and says how the fight's going once in a while.
    pub fn drive_view(&mut self, dt: Duration) -> f32 {
        let paused = self.controls.is_paused();
        let view_dt = if paused { 0.0 } else { dt.as_secs_f32() };
        let (look, zoom) = (self.controls.look(), self.controls.camera_zoom());
        self.shown.fight.show.drive_camera(view_dt, look, zoom);
        if let Some(game) = &mut self.game {
            // The flow's holds and banners are on the real clock, and stop with the pause.
            game.update(view_dt);
            // Held covered while a restart's run stands over frames under it (M4 H4).
            let ask = if self.run_standing.is_some() { Some(WipeAsk::Cover) } else { game.flow().wipe_ask() };
            self.shown.ask_wipe(ask, dt.as_secs_f32());
        }
        self.report(dt);
        view_dt
    }

    /// A line each second of a fight, so a run on a device can be read from its log.
    fn report(&mut self, dt: Duration) {
        self.report_in = self.report_in.saturating_sub(dt);
        if self.on_title() || !self.report_in.is_zero() {
            return;
        }
        self.report_in = REPORT_EVERY;
        let (Some(combat), Some((values, _))) =
            (&self.shown.fight.combat, self.shown.fight.show.hud_values())
        else {
            return;
        };
        tracing::info!(
            target: LOG_TARGET,
            tick = combat.simulation().tick(),
            player_hp = values.player.hp,
            enemy_hp = values.enemy.map(|enemy| enemy.hp),
            "the fight goes on"
        );
    }
}

/// How often the player on the field has been stood somewhere anew, as at a beat's checkpoint.
fn times_placed(combat: &Combat) -> Option<u32> {
    let sim = combat.simulation();
    let player = *combat.cast().first()?;
    sim.actor(sim.party().on_field(player)).map(|actor| actor.teleports)
}

/// The run `combat` plays as it ends, kept in `ended` if anything asked for runs as they end.
fn keep_ended_run(ended: &mut Option<Vec<RunSoFar>>, combat: Option<&Combat>) {
    if let (Some(ended), Some(run)) = (ended, combat.and_then(Combat::so_far)) {
        ended.push(run);
    }
}

/// Whether `event` starts something, which a menu that's up keeps to itself. What ends something goes on, so
/// the bindings hear the end of what they saw begin.
fn is_press(event: &Event) -> bool {
    match event {
        Event::Key(key) => key.down,
        Event::MouseButton(button) => button.down,
        Event::Touch(touch) => touch.phase == TouchPhase::Down,
        Event::Gamepad { event: GamepadEvent::Button { down, .. }, .. } => *down,
        _ => false,
    }
}

/// What of the player's settings a run reads, given before every step: auto-target's strength (M4 A1) and the
/// timing assist (M4 A6), and nothing else. A run stood or restarted since starts on the normal strength with
/// the assist off, and a recording keeps only a change, so every run on those records as before. Every other
/// setting is presentation.
fn give_the_run(settings: &PlayerSettings, combat: &mut Combat) {
    combat.set_auto_target(settings.auto_target);
    combat.set_timing_assist(settings.timing_assist);
}

impl SceneShow for GameShow {
    fn declare_pipelines(&self, inventory: &mut PipelineInventory) {
        self.shown.declare_pipelines(inventory);
        inventory.ui = true;
        inventory.insets |= self.menus.as_deref().is_some_and(GameMenus::holds_insets);
        // Photo mode (M6 W18) pulls focus, and its weather may go wet, rain or snow and lay a cover (M6 V5)
        // wherever it opens.
        if self.menus.as_deref().is_some_and(|menus| menus.holds(ScreenModel::Photo)) {
            inventory.focus = true;
            inventory.wet_surfaces = true;
            inventory.cover_surfaces = true;
            inventory.precipitation = true;
        }
    }

    fn step(&mut self, scene: &mut Scene, laps: &mut FrameLaps) {
        if self.holds_step() {
            return;
        }
        let mut stopwatch = Stopwatch::start();
        if let (Some(menus), Some(combat)) = (&self.menus, self.shown.fight.combat.as_mut()) {
            give_the_run(menus.settings(), combat);
        }
        let mut bindings = self.controls.source(self.camera_yaw);
        read_bindings(self.shown.fight.combat.as_mut(), &mut bindings, PLAYER);
        laps.simulation += stopwatch.lap();
        // The flow acts on the step before the stage follows it: a beat's timeline starts between this step
        // and the next, and the stage starts a run only on the step it came after, so one that holds the
        // simulation is held from its first frame rather than ended by the next step.
        self.follow_game_step();
        let followed = self.shown.fight.follow_step(scene, laps);
        self.shown.hear(followed);
        self.shown.queue_damage();
        self.follow_triggers();
    }

    fn end_steps(&mut self, scene: &mut Scene, dt: f32) {
        self.shown.end_steps(scene, dt);
    }

    fn tier_changed(&mut self, scene: &mut Scene, tier: TierId, streaming: StreamSettings) {
        self.shown.tier_changed(scene, tier, streaming);
    }

    fn follow_content(&mut self, scene: &mut Scene, content: &mut Content, changes: ContentChanges) {
        self.follow_warm_up(content);
        self.stand_asked_run(scene, content);
        self.shown.follow_content(scene, content, changes);
    }

    fn place_props(&mut self, alpha: f32, zone: Option<AssetId>, props: &mut Placing<'_>) -> bool {
        self.shown.place_props(alpha, zone, props)
    }

    fn list(&mut self, scene: &mut Scene, list: &mut List, content: &Content, alpha: f32) {
        self.shown.list(scene, list, content, alpha);
    }

    fn pose(&mut self, scene: &mut Scene, listed: &mut Posing, content: &Content, alpha: f32) {
        self.shown.pose(scene, listed, content, alpha);
    }

    fn posed(&mut self, scene: &mut Scene, frame: &Finished) {
        self.shown.posed(scene, frame);
    }

    fn begin_interface(&mut self, pages: UiPageState) {
        self.shown.begin_interface(pages);
        if let Some(menus) = &mut self.menus {
            menus.follow_pages(pages);
        }
    }

    fn present(&mut self, scene: &mut Scene, alpha: f32, aspect: Option<f32>) {
        self.shown.present(scene, alpha, aspect);
        // Photo mode's camera, over the director's (M6 W18).
        let fight = &self.shown.fight.show;
        if let (Some(photo), Some(head), Some(feet)) =
            (self.photo.as_deref_mut(), fight.player_head(alpha), fight.player_feet(alpha))
        {
            photo.aim(scene, head, feet);
        }
        // The character screen's inset shows a showcase of the character while it's open, and none after.
        let wanted = self.menus.as_ref().is_some_and(|menus| menus.shows(ScreenModel::Character));
        match (wanted, self.showcase) {
            (true, None) => self.showcase = Some(scene.spawn_showcase(scene.character(), CHARACTER_INSET)),
            (false, Some(showcase)) => {
                scene.despawn_showcase(showcase);
                self.showcase = None;
            }
            _ => {}
        }
    }

    fn write_effects(&mut self, frame: &mut VfxFrame, alpha: f32) {
        self.shown.write_effects(frame, alpha);
    }

    fn filter_effects(&mut self, frame: &mut VfxFrame) {
        self.shown.filter_effects(frame);
    }

    fn camera_motion(&self) -> f32 {
        self.shown.camera_motion()
    }

    fn adjust_post(&mut self, post: &mut sapphire_render::PostParams) {
        self.shown.adjust_post(post);
        if let Some(photo) = self.photo.as_deref() {
            photo.adjust_post(post);
        }
    }

    fn draw_interface(&mut self, size: (u32, u32), list: &mut UiDrawList) {
        // Photo mode's picture is the world alone (M6 W18).
        if self.taking_picture {
            return;
        }
        // And under its screen the fight's own interface doesn't draw, as the HUD's words don't.
        if self.shows_photo_mode() {
            if let Some(menus) = &mut self.menus {
                menus.draw(size, list);
            }
            return;
        }
        // A cut-in (M5 L10) goes under the fight's interface and the game's screens, the HUD's among them.
        let under = list.quads.len() as u32;
        if let Some(menus) = &mut self.menus {
            self.shown.draw_under_wipe(size, list);
            self.panel.follow(menus, &self.shown.fight.dialogue);
            // What a cutscene says at the playhead this frame shows, so a line comes up with its frame and
            // its cue; with none, the captions of a fight's voice lines (M4 A2), the player's side's named as
            // theirs, two at most, the earlier above (M4 A8). A conversation's panel says its own lines, so
            // none shows over it. The fight's words step aside for a cutscene, as its bars and buttons do. The
            // player's choices say whether subtitles show, whether they name who's speaking, and how they look.
            let show = &self.shown.fight.show;
            let subtitles = menus.settings().subtitles.clone();
            let cutscene = show.timeline_player().and_then(|player| player.subtitle());
            let (earlier, said) = match cutscene {
                Some(line) => (None, Some((line.key, line.speaker))),
                None => {
                    let mut captions = show
                        .captions()
                        .map(|caption| (caption.key, caption.by_player.then_some(PLAYER_SPEAKER)));
                    let (first, second) = (captions.next(), captions.next());
                    if second.is_some() { (first, second) } else { (None, first) }
                }
            };
            let shown = subtitles.shown && !self.panel.is_up();
            let [earlier, said] = [earlier, said].map(|line| line.filter(|_| shown));
            let [earlier_speaker, speaker] = [earlier, said]
                .map(|line| line.and_then(|(_, speaker)| speaker).filter(|_| subtitles.speakers));
            if let Some(model) = menus.model_mut::<HudModel>(MenuScreen::HUD) {
                model.follow_subtitle_look(&subtitles);
                model.follow_subtitle(said.map(|(key, _)| key), speaker);
                model.follow_earlier_subtitle(earlier.map(|(key, _)| key), earlier_speaker);
                model.fight_words = if show.plays_cutscene() { 0.0 } else { 1.0 };
            }
            // A trip's wipe runs on the fight's time, which a pause stops, so the pause goes over it. A restart's
            // runs on real time and covers the pause that asked for it.
            let trip = self.fight_open && show.trip_phase().is_some();
            match &mut self.shown.wipe {
                Some(wipe) if trip => menus.draw_with_wipe_under_pause(size, list, wipe),
                Some(wipe) => menus.draw_with_wipe(size, list, wipe),
                None => menus.draw(size, list),
            }
        } else {
            self.shown.draw_fight_interface(size, list);
        }
        self.shown.fight.show.draw_cutin(size, list, under);
    }

    fn cutin_shot(&self) -> Option<sapphire_stage::cutin::CutInShot<'_>> {
        self.shown.fight.show.cutin_shot()
    }

    /// Under the pause and the screens it opens (M6 F7): a modal screen over the paused fight, which stands
    /// still, so only ambient motion would move under it. Not under photo mode (M6 W18), whose camera, look and
    /// light move over the still fight. A conversation's panel is modal too, but its world
    /// moves on under it; and the title's scene lives under the title, with no fight open.
    fn holds_scene(&self) -> bool {
        self.fight_open
            && self.controls.is_paused()
            && !self.shows_photo_mode()
            && self.photo.is_none()
            && !self.taking_picture
            && self.settling_after_photo == 0
            && !self.panel.is_up()
            && self.menus.as_deref().is_some_and(GameMenus::is_modal)
    }

    fn inset_shots(&self, visit: &mut dyn FnMut(sapphire_stage::InsetShot<'_>)) {
        self.shown.inset_shots(visit);
        if let Some(menus) = &self.menus {
            menus.inset_shots(visit);
        }
    }

    fn draw_debug(&mut self, scene: &Scene) {
        self.shown.draw_debug(scene);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use game_combat::dialogue::DialogueRunner;
    use game_ui::menus::SIZES;
    use sapphire_assets::ui::UiDocument;
    use sapphire_core::Name;
    use sapphire_dialogue::{Dialogue, DialogueDocument, FlagRegistry};
    use sapphire_gameplay::{ActorActions, Buttons, Stick, TickActions};
    use sapphire_loc::StringTable;
    use sapphire_platform::{
        KeyEvent, Keycode, Modifiers, MouseButton, MouseButtonEvent, MouseMotionEvent, Scancode, WindowId,
    };
    use sapphire_stage::content::ScreenAssets;

    use super::*;
    use crate::document::FlowDocument;
    use crate::flow::Run;

    const SIZE: (u32, u32) = (1280, 720);
    /// Longer than anything a screen does.
    const SETTLE: u64 = 2_000_000_000;

    /// A show moves by value through a boot's frames, and a release the boot installs makes it again from
    /// inside them (M4 H4): at 31 KiB, with the fight and the menus in it, the install's launch overflowed an
    /// Android emulator's main thread. Box the next field rather than raise this.
    #[test]
    fn a_show_is_small_enough_to_move_on_the_main_thread() {
        let size = size_of::<GameShow>();
        assert!(size <= 8 * 1024, "a show takes {size} bytes");
    }

    #[test]
    fn startup_reads_the_manifest_and_each_document_once() {
        use std::cell::RefCell;
        use std::collections::BTreeSet;

        let seen = RefCell::new(BTreeSet::new());
        let (_, _, flow) = read_documents(&|path| {
            assert!(seen.borrow_mut().insert(path.to_owned()), "read {path} twice");
            let text = match path {
                "documents/game.documents.ron" => include_str!("../../../content/game.documents.ron"),
                "documents/game.flow.ron" => include_str!("../../../content/game.flow.ron"),
                "documents/flags.ron" => include_str!("../../../content/flags.ron"),
                "documents/ui/menus.ron" => include_str!("../../../content/ui/menus.ron"),
                _ => return Err(format!("unexpected document {path}")),
            };
            Ok(text.as_bytes().to_vec())
        })
        .unwrap();
        assert!(flow.is_some());
        assert_eq!(seen.into_inner().len(), 4);
    }

    /// The game's screens.
    fn screens() -> MenuDocument {
        MenuDocument::from_ron(include_str!("../../../content/ui/menus.ron")).expect("reads")
    }

    /// A show with the game's documents up and no words in them, not yet drawn.
    fn undrawn() -> GameShow {
        undrawn_as(|_| {})
    }

    /// The same, with `ask` asking it for what it offers before its menus are made.
    fn undrawn_as(ask: impl FnOnce(&mut GameShow)) -> GameShow {
        let ui = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content/ui");
        let documents = screens().screens.into_iter().map(|screen| {
            let text = std::fs::read_to_string(ui.join(format!("{}.ui.ron", screen.name))).unwrap();
            UiDocument::from_document(&text).unwrap()
        });
        let assets = ScreenAssets {
            documents: documents.collect(),
            tables: vec![StringTable { locale: "en".to_owned(), ..StringTable::default() }],
            fonts: Vec::new(),
        };
        let mut show = GameShow::new(FightDocuments::shipped(), screens(), PlayerSettings::default())
            .expect("the bindings parse");
        ask(&mut show);
        let mut menus = GameMenus::new(assets, show.atlas.clone(), show.setup.clone()).unwrap();
        menus.open(MenuScreen::TITLE);
        show.menus = Some(Box::new(menus));
        show
    }

    /// The same drawn once, and its clock.
    fn show() -> (GameShow, u64) {
        let mut show = undrawn();
        let mut clock = 0;
        frame(&mut show, &mut clock);
        (show, clock)
    }

    /// What a frame does to the menus and the bindings, with time for what moves to settle. Returns whether
    /// the player left.
    fn frame(show: &mut GameShow, clock: &mut u64) -> bool {
        *clock += SETTLE;
        let now = Timestamp::from_nanos(*clock);
        let left = show.update_menus(now);
        show.follow_input(now);
        show.draw_interface(SIZE, &mut UiDrawList::default());
        left
    }

    fn key(clock: u64, scancode: Scancode, down: bool) -> Event {
        Event::Key(KeyEvent {
            timestamp: Timestamp::from_nanos(clock),
            window: WindowId::from_raw(1),
            scancode,
            keycode: Keycode(0),
            modifiers: Modifiers::default(),
            down,
            repeat: false,
        })
    }

    /// A key down and up, each its own frame. Returns whether the player left.
    fn press(show: &mut GameShow, clock: &mut u64, scancode: Scancode) -> bool {
        show.handle_event(&key(*clock + 1, scancode, true));
        let left = frame(show, clock);
        show.handle_event(&key(*clock + 1, scancode, false));
        frame(show, clock) || left
    }

    fn is_open(show: &GameShow, screen: MenuScreen) -> bool {
        show.menus.as_ref().unwrap().is_open(screen)
    }

    /// A fight up and playing.
    fn fight() -> (GameShow, u64) {
        let (mut show, mut clock) = show();
        press(&mut show, &mut clock, Scancode::RETURN);
        assert!(!show.on_title());
        (show, clock)
    }

    /// The character screen's inset is declared from the documents, before it opens, so the first open builds
    /// nothing.
    #[test]
    fn the_character_screen_s_inset_is_declared_before_it_opens() {
        let show = undrawn();
        assert!(!is_open(&show, MenuScreen::named("character")));
        let mut inventory = PipelineInventory::default();
        show.declare_pipelines(&mut inventory);
        assert!(inventory.insets && inventory.ui);
    }

    /// The menus and the HUD draw from one atlas, which opening the fight hands on rather than painting again:
    /// a frame's list has one. Opening twice keeps the HUD that's up.
    #[test]
    fn opening_the_fight_keeps_the_one_atlas() {
        let (mut show, mut clock) = show();
        let mut list = UiDrawList::default();
        show.draw_interface(SIZE, &mut list);
        let image = list.atlas.clone().expect("the title's atlas");
        show.open_fight();
        frame(&mut show, &mut clock);
        list.reset();
        show.draw_interface(SIZE, &mut list);
        assert!(Arc::ptr_eq(&image, list.atlas.as_ref().expect("the HUD's atlas")));
        let first = list.quads.clone();
        show.open_fight();
        list.reset();
        show.draw_interface(SIZE, &mut list);
        assert_eq!(first, list.quads, "opening twice keeps the live HUD");
    }

    #[test]
    fn boot_and_menus_agree_on_unknown_saved_languages() {
        let show = undrawn_as(|show| {
            show.setup.settings.language = "ja-JP".into();
            show.setup.settings.voice_language = "ja".into();
        });
        assert_eq!(show.language(), "en");
        let settings = show.menus().unwrap().settings();
        assert_eq!(settings.known_language(), show.language());
        assert_eq!(settings.known_voice_language(), "ja");
    }

    #[test]
    fn a_pad_already_connected_at_handoff_plays_the_title_and_fight() {
        use sapphire_input::{DeviceKind, GamepadFamily};
        use sapphire_platform::{GamepadButton, GamepadId, GamepadType};

        let gamepad = GamepadId::from_raw(41);
        let mut show = undrawn();
        let mut clock = 0;
        let added = Event::Gamepad {
            timestamp: Timestamp::default(),
            gamepad,
            event: GamepadEvent::Added { kind: GamepadType::PlayStation5 },
        };
        show.handle_event(&added);
        show.handle_event(&added);
        frame(&mut show, &mut clock);
        assert!(show.on_title());
        assert_eq!(show.controls.input().gamepads(), 1);
        let south = |at, down| Event::Gamepad {
            timestamp: Timestamp::from_nanos(at),
            gamepad,
            event: GamepadEvent::Button { button: GamepadButton::South, down },
        };
        for down in [true, false] {
            show.handle_event(&south(clock + 1, down));
            frame(&mut show, &mut clock);
        }
        assert!(!show.on_title());
        assert_eq!(show.controls.next_actions(0.0).buttons, Buttons::NONE);
        show.handle_event(&south(clock + 1, true));
        frame(&mut show, &mut clock);
        assert_eq!(show.controls.next_actions(0.0).buttons, Buttons::DODGE);
        assert_eq!(show.controls.input().active_gamepad(), Some(gamepad));
        assert_eq!(
            show.controls.input().last_device(),
            Some(DeviceKind::Gamepad(GamepadFamily::PlayStation))
        );
        show.handle_event(&Event::Gamepad {
            timestamp: Timestamp::from_nanos(clock + 1),
            gamepad,
            event: GamepadEvent::Removed,
        });
        frame(&mut show, &mut clock);
        assert_eq!(show.controls.input().gamepads(), 0);
        assert_eq!(show.controls.input().active_gamepad(), None);
    }

    #[test]
    fn title_axes_cannot_leave_a_tap_or_pull_for_the_first_step() {
        use sapphire_platform::{GamepadAxis, GamepadId, GamepadType};

        for held in [true, false] {
            let (mut show, mut clock) = show();
            let pad = |at, event| Event::Gamepad {
                timestamp: Timestamp::from_nanos(at),
                gamepad: GamepadId::from_raw(1),
                event,
            };
            let axis = |at, axis, value| pad(at, GamepadEvent::Axis { axis, value });
            let trigger = GamepadAxis::RightTrigger;
            show.handle_event(&pad(clock + 1, GamepadEvent::Added { kind: GamepadType::XboxOne }));
            show.handle_event(&axis(clock + 2, GamepadAxis::LeftX, 1.0));
            frame(&mut show, &mut clock);
            show.handle_event(&axis(clock + 1, GamepadAxis::LeftX, 0.0));
            show.handle_event(&axis(clock + 2, trigger, 1.0));
            if !held {
                show.handle_event(&axis(clock + 3, trigger, 0.0));
            }
            show.handle_event(&key(clock + 4, Scancode::RETURN, true));
            frame(&mut show, &mut clock);
            assert!(!show.on_title());
            for _ in 0..2 {
                assert_eq!(show.controls.next_actions(0.0), ActorActions::NEUTRAL);
                frame(&mut show, &mut clock);
            }
            show.handle_event(&axis(clock + 1, trigger, 0.0));
            show.handle_event(&axis(clock + 2, trigger, 1.0));
            frame(&mut show, &mut clock);
            assert_eq!(show.controls.next_actions(0.0).buttons, Buttons::ULTIMATE);
        }
    }

    #[test]
    fn the_title_discards_a_confirm_queued_before_suspension() {
        use sapphire_platform::LifecycleEvent;

        let (mut show, mut clock) = show();
        show.handle_event(&key(clock + 1, Scancode::RETURN, true));
        show.handle_event(&Event::Lifecycle {
            timestamp: Timestamp::from_nanos(clock + 2),
            event: LifecycleEvent::WillEnterBackground,
        });
        show.leave_foreground();
        assert!(!frame(&mut show, &mut clock));
        assert!(show.on_title());
        press(&mut show, &mut clock, Scancode::RETURN);
        assert!(!show.on_title());
    }

    #[test]
    fn starting_from_the_title_opens_the_fight_and_the_press_doesnt_also_swing() {
        let (mut show, mut clock) = show();
        assert!(show.on_title() && is_open(&show, MenuScreen::TITLE));
        // Combat's light attack is nothing on a title, then or later.
        show.handle_event(&key(clock + 1, Scancode::J, true));
        frame(&mut show, &mut clock);
        assert!(show.on_title());
        show.handle_event(&key(clock + 1, Scancode::RETURN, true));
        frame(&mut show, &mut clock);
        assert!(!show.on_title());
        assert!(show.shown.hud.is_some(), "the fight's HUD comes with it");
        assert_eq!(show.controls.next_actions(0.0).buttons, Buttons::default());
        frame(&mut show, &mut clock);
        assert!(!is_open(&show, MenuScreen::TITLE) && is_open(&show, MenuScreen::HUD));
        // Once it's gone, the key's combat's.
        show.handle_event(&key(clock + 1, Scancode::J, false));
        frame(&mut show, &mut clock);
        show.handle_event(&key(clock + 1, Scancode::J, true));
        frame(&mut show, &mut clock);
        assert_ne!(show.controls.next_actions(0.0).buttons, Buttons::default());
    }

    #[test]
    fn back_on_the_title_leaves() {
        let (mut show, mut clock) = show();
        assert!(press(&mut show, &mut clock, Scancode::ESCAPE));
    }

    #[test]
    fn a_lost_device_restores_only_a_notice_that_was_still_open() {
        for opened in [false, true] {
            let mut show = undrawn();
            if opened {
                assert!(show.offer_flash_notice());
            }
            let reload = show.end_for_reload();
            let mut next = undrawn();
            next.reload_from(&reload);
            assert_eq!(is_open(&next, MenuScreen::NOTICE), opened);
            assert!(!next.settings().flash_notice_read);
        }
    }

    /// The run a player left for the title is over as soon as the wipe starts to cover it: a device lost then
    /// comes back to the title, not to that run.
    #[test]
    fn a_device_lost_on_the_way_to_the_title_comes_back_to_the_title() {
        use std::fs;

        let dir = std::env::temp_dir().join(format!("game_flow-lost-to-title-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let stood = || {
            let document = FlowDocument::from_ron(include_str!("../../../content/game.flow.ron")).unwrap();
            let registry = FlagRegistry::from_ron(include_str!("../../../content/flags.ron")).unwrap();
            let registered = registry.flags.iter().map(|flag| Name::new(flag)).collect();
            let store = crate::progress::progress_store(&dir, |path, bytes| fs::write(path, bytes));
            let setup = GameSetup { store: Some(store), ..GameSetup::default() };
            undrawn().with_game(Game::new(FlowContent { document, registered }, setup).unwrap())
        };
        let mut show = stood();
        show.choose(FlowCommand::NewGame);
        show.choose(FlowCommand::Pause);
        show.choose(FlowCommand::ToTitle);
        assert!(matches!(
            flow_state(&show),
            FlowState::Restarting { then: After::Title, covered: false, .. }
        ));
        let reload = show.end_for_reload();

        let mut next = stood();
        assert!(next.game().unwrap().flow().can_continue(), "the save's there to go back to");
        next.reload_from(&reload);
        assert!(next.on_title());
        assert_eq!(flow_state(&next), FlowState::Title { stood: Run::Saved });
        fs::remove_dir_all(dir).unwrap();
    }

    /// Progress that isn't on disk is the session's, which a lost device doesn't end: the next game goes on from
    /// it, still leaving alone a save it can't read, and trying again where only the write had failed.
    #[test]
    fn progress_that_isnt_on_disk_outlives_a_lost_device() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::{fs, io};

        use sapphire_save::{ProgressStore, Slot};

        use crate::game::SaveStatus;
        use crate::progress::Progress;

        let (kind, look) = (AssetId::from_bytes([1; 16]), AssetId::from_bytes([2; 16]));
        for status in [SaveStatus::Unreadable, SaveStatus::Failed] {
            let dir = std::env::temp_dir().join(format!("game_flow-{status:?}-{}", std::process::id()));
            fs::create_dir_all(&dir).unwrap();
            let full = Arc::new(AtomicBool::new(false));
            let disk = Arc::clone(&full);
            let store = ProgressStore::<Progress>::new(&dir, "progress", move |path, bytes| {
                if disk.load(Ordering::SeqCst) {
                    return Err(io::Error::other("no room"));
                }
                fs::write(path, bytes)
            });
            if status == SaveStatus::Unreadable {
                fs::create_dir(store.slot_path(Slot::A)).unwrap();
            }
            let stood = |unsaved| {
                let document =
                    FlowDocument::from_ron(include_str!("../../../content/game.flow.ron")).unwrap();
                let registry = FlagRegistry::from_ron(include_str!("../../../content/flags.ron")).unwrap();
                let registered = registry.flags.iter().map(|flag| Name::new(flag)).collect();
                let setup = GameSetup { store: Some(store.clone()), unsaved, ..GameSetup::default() };
                let mut game = Game::new(FlowContent { document, registered }, setup).unwrap();
                let combat = Combat::new(&game.first_run()).unwrap();
                let mut show = undrawn().with_game(game);
                show.shown.fight.attach_combat(Some(combat));
                show
            };
            let mut show = stood(None);
            show.choose(FlowCommand::NewGame);
            show.game.as_mut().unwrap().finish();
            full.store(true, Ordering::SeqCst);
            show.keep_look(kind, Some(look));
            let reload = show.end_for_reload();
            let progress = show.game().unwrap().progress().cloned().unwrap();
            assert_eq!(progress.look(kind), Some(look));
            assert_eq!(show.game().unwrap().save_status(), status);

            let mut next = stood(reload.unsaved.clone());
            next.reload_from(&reload);
            assert!(matches!(flow_state(&next), FlowState::Paused { .. }), "{status:?}: back at the pause");
            assert_eq!(next.game().unwrap().progress(), Some(&progress), "{status:?}");
            assert_eq!(next.game().unwrap().save_status(), status);

            // The disk has room again.
            full.store(false, Ordering::SeqCst);
            next.finish().unwrap();
            if status == SaveStatus::Unreadable {
                assert_eq!(next.game().unwrap().save_status(), status);
                assert!(!store.slot_path(Slot::B).exists(), "nothing's written beside what can't be read");
            } else {
                assert_eq!(store.load().unwrap().unwrap().value, progress);
            }
            fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn a_second_loss_during_warm_up_keeps_the_pending_resume_or_newer_choice() {
        let reload = Reload {
            settings: PlayerSettings::default(),
            unsaved: None,
            run: true,
            played: true,
            notice: false,
            pending: None,
            picture: Saved::None,
            publishing: None,
        };
        let mut show = undrawn();
        show.play_waits = true;
        show.reload_from(&reload);
        assert_eq!(show.end_for_reload(), reload);
        let mut show = undrawn();
        show.play_waits = true;
        show.reload_from(&reload);
        show.open_fight();
        let newer = show.end_for_reload();
        assert_eq!(newer.pending, Some(FlowCommand::Continue));
        assert!(!newer.played);
    }

    /// A launch with a player at it shows the photosensitivity notice over the title until it's read (M4 A3).
    /// Focus starts on going on, which marks it read and hands the app the settings to keep, once; the notice
    /// offers the flashes setting, and back goes on too.
    #[test]
    fn the_flash_notice_shows_until_it_is_read_and_offers_the_setting() {
        let (mut show, mut clock) = show();
        assert!(show.offer_flash_notice());
        frame(&mut show, &mut clock);
        assert!(is_open(&show, MenuScreen::NOTICE) && show.on_title());
        press(&mut show, &mut clock, Scancode::RETURN);
        frame(&mut show, &mut clock);
        assert!(!is_open(&show, MenuScreen::NOTICE));
        assert!(show.on_title() && is_open(&show, MenuScreen::TITLE), "the press was the notice's alone");
        let kept = show.take_changed_settings().expect("read");
        assert!(kept.flash_notice_read);
        assert_eq!(kept.flashes, game_ui::menus::Flashes::Normal);
        assert_eq!(show.take_changed_settings(), None, "once");
        assert!(!show.offer_flash_notice(), "read, it isn't shown again");

        let (mut show, mut clock) = self::show();
        assert!(show.offer_flash_notice());
        frame(&mut show, &mut clock);
        press(&mut show, &mut clock, Scancode::UP);
        press(&mut show, &mut clock, Scancode::RETURN);
        let chosen = show.take_changed_settings().expect("the setting stepped");
        assert_eq!((chosen.flashes, chosen.flash_notice_read), (game_ui::menus::Flashes::Reduced, false));
        assert!(is_open(&show, MenuScreen::NOTICE), "stepping the setting stays on the notice");
        press(&mut show, &mut clock, Scancode::ESCAPE);
        frame(&mut show, &mut clock);
        assert!(!is_open(&show, MenuScreen::NOTICE) && show.on_title(), "back left the notice, not the game");
        assert!(show.take_changed_settings().expect("read by back").flash_notice_read);
        let fight = &show.shown.fight.show;
        assert!(fight.effect_scale().flash_swing < 1.0, "the setting reached the fight");
    }

    #[test]
    fn a_title_that_was_never_drawn_doesnt_come_up_over_the_fight() {
        // What `--open-fight` does.
        let mut show = undrawn();
        show.open_fight();
        frame(&mut show, &mut 0);
        assert!(!is_open(&show, MenuScreen::TITLE));
        assert!(is_open(&show, MenuScreen::HUD));
    }

    /// M6 W18: once photo mode closes, the pause holds its picture again only after eight frames have settled
    /// temporal AA from its cut, and then does.
    #[test]
    fn the_pause_holds_again_once_photo_modes_cut_has_settled() {
        let (mut show, mut clock) = fight();
        press(&mut show, &mut clock, Scancode::ESCAPE);
        assert!(show.holds_scene());
        show.left_photo_mode();
        for left in (1..=crate::photo::PICTURE_FRAMES).rev() {
            assert!(!show.holds_scene(), "{left} frames to settle");
            show.settle_after_photo();
        }
        assert!(show.holds_scene(), "settled");
        show.settle_after_photo();
        assert!(show.holds_scene(), "and stays");
    }

    #[test]
    fn a_press_before_focus_loss_stays_with_the_fight() {
        use sapphire_platform::{GamepadButton, GamepadId, GamepadType};

        for background in [false, true] {
            for scan in [Some(Scancode::BACKSPACE), Some(Scancode::ESCAPE), Some(Scancode::J), None] {
                let (mut show, mut clock) = fight();
                let gamepad = GamepadId::from_raw(2);
                let pad =
                    |event| Event::Gamepad { timestamp: Timestamp::from_nanos(clock + 1), gamepad, event };
                if let Some(scan) = scan {
                    show.handle_event(&key(clock + 1, scan, true));
                    show.handle_event(&key(clock + 2, scan, false));
                } else {
                    show.handle_event(&pad(GamepadEvent::Added { kind: GamepadType::XboxOne }));
                    show.handle_event(&pad(GamepadEvent::Button { button: GamepadButton::Back, down: true }));
                }
                let timestamp = Timestamp::from_nanos(clock + 3);
                if background {
                    show.handle_event(&Event::Lifecycle {
                        timestamp,
                        event: LifecycleEvent::WillEnterBackground,
                    });
                } else {
                    show.handle_event(&Event::Window {
                        timestamp,
                        window: WindowId::from_raw(1),
                        event: WindowEvent::FocusLost,
                    });
                }
                show.controls.set_paused(true);
                if background {
                    show.follow_pause();
                }
                assert!(!frame(&mut show, &mut clock));
                assert!(show.controls.is_paused() && !show.controls.is_resuming());
                assert!(!show.controls.wants_to_leave());
                frame(&mut show, &mut clock);
                assert!(!press(&mut show, &mut clock, Scancode::ESCAPE));
                assert!(!show.controls.is_paused());
                let expected = if scan == Some(Scancode::J) { Buttons::LIGHT } else { Buttons::NONE };
                assert_eq!(show.controls.next_actions(0.0).buttons, expected);
                assert_eq!(show.controls.next_actions(0.0).buttons, Buttons::NONE);
            }
        }
    }

    #[test]
    fn the_pause_follows_whoever_asks_and_back_goes_one_screen_at_a_time() {
        let (mut show, mut clock) = fight();
        assert!(!show.holds_scene(), "the fight under the HUD moves");
        press(&mut show, &mut clock, Scancode::ESCAPE);
        assert!(show.controls.is_paused(), "the key is combat's while no menu's up");
        assert!(is_open(&show, MenuScreen::PAUSE));
        assert!(show.holds_scene(), "the paused fight holds under the pause (M6 F7)");

        // Settings over the pause: back leaves it, and the fight stays paused.
        show.menus.as_mut().unwrap().open(MenuScreen::named("settings"));
        frame(&mut show, &mut clock);
        press(&mut show, &mut clock, Scancode::ESCAPE);
        frame(&mut show, &mut clock);
        assert!(!is_open(&show, MenuScreen::named("settings")) && is_open(&show, MenuScreen::PAUSE));
        assert!(show.controls.is_paused() && show.holds_scene());

        // Back from the pause resumes.
        press(&mut show, &mut clock, Scancode::ESCAPE);
        frame(&mut show, &mut clock);
        assert!(!show.controls.is_paused() && !is_open(&show, MenuScreen::PAUSE));
        assert!(!show.holds_scene(), "and the world's drawn again");

        // What pauses from outside: focus going, say.
        show.controls.set_paused(true);
        frame(&mut show, &mut clock);
        assert!(is_open(&show, MenuScreen::PAUSE));
        assert!(!press(&mut show, &mut clock, Scancode::J), "no menu row is J, and combat's isn't heard");
        assert!(show.controls.is_paused());
    }

    #[test]
    fn start_and_p_close_the_pause_they_opened() {
        use sapphire_platform::{GamepadButton, GamepadId, GamepadType};

        let gamepad = GamepadId::from_raw(3);
        let (mut show, mut clock) = fight();
        let pad = |clock, event| Event::Gamepad { timestamp: Timestamp::from_nanos(clock), gamepad, event };
        show.handle_event(&pad(clock + 1, GamepadEvent::Added { kind: GamepadType::XboxOne }));
        for with_pad in [true, false] {
            for paused in [true, false] {
                if with_pad {
                    for down in [true, false] {
                        let event = GamepadEvent::Button { button: GamepadButton::Start, down };
                        show.handle_event(&pad(clock + 1, event));
                        frame(&mut show, &mut clock);
                    }
                } else {
                    press(&mut show, &mut clock, Scancode::P);
                }
                frame(&mut show, &mut clock);
                assert_eq!(show.controls.is_paused(), paused, "with a pad: {with_pad}");
                assert_eq!(is_open(&show, MenuScreen::PAUSE), paused, "with a pad: {with_pad}");
            }
        }
    }

    /// The pause's way back stands the fight behind the title, whose continue goes on with it.
    #[test]
    fn the_pause_goes_back_to_the_title_and_its_continue_goes_on_with_the_fight() {
        let (mut show, mut clock) = fight();
        press(&mut show, &mut clock, Scancode::ESCAPE);
        assert!(is_open(&show, MenuScreen::PAUSE));
        show.commands.push(MenuCommand::ToTitle);
        frame(&mut show, &mut clock);
        frame(&mut show, &mut clock);
        assert!(show.on_title() && is_open(&show, MenuScreen::TITLE));
        assert!(!is_open(&show, MenuScreen::PAUSE) && !is_open(&show, MenuScreen::HUD));
        assert!(show.shown.hud.is_none() && !show.controls.is_paused());
        let menus = show.menus.as_mut().unwrap();
        assert!(menus.model_mut::<game_ui::menus::MenuModel>(MenuScreen::TITLE).unwrap().can_continue);
        frame(&mut show, &mut clock);
        let focus = show.menus.as_ref().unwrap().tree(MenuScreen::TITLE).unwrap().focus_name();
        assert_eq!(focus, Some("continue"), "focus starts on the run to go on with");

        press(&mut show, &mut clock, Scancode::RETURN);
        assert!(!show.on_title() && show.shown.hud.is_some());
        frame(&mut show, &mut clock);
        assert!(is_open(&show, MenuScreen::HUD) && !is_open(&show, MenuScreen::TITLE));
    }

    /// A playtest's pause has a mark (M4 F1), which resumes the run and is heard once; the show keeps each run
    /// as it ends. A show that wasn't asked has neither.
    #[test]
    fn a_playtest_s_pause_marks_and_its_runs_are_kept() {
        let (mut plain, mut clock) = fight();
        press(&mut plain, &mut clock, Scancode::ESCAPE);
        let menus = plain.menus.as_mut().unwrap();
        assert!(!menus.model_mut::<game_ui::menus::MenuModel>(MenuScreen::PAUSE).unwrap().can_mark);
        plain.finish().unwrap();
        assert!(plain.take_ended_runs().is_empty(), "nobody asked");

        let mut show = undrawn_as(|show| {
            show.offer_marks();
            show.keep_ended_runs();
        });
        let mut clock = 0;
        frame(&mut show, &mut clock);
        press(&mut show, &mut clock, Scancode::RETURN);
        press(&mut show, &mut clock, Scancode::ESCAPE);
        assert!(show.controls.is_paused() && is_open(&show, MenuScreen::PAUSE));
        let menus = show.menus.as_mut().unwrap();
        assert!(menus.model_mut::<game_ui::menus::MenuModel>(MenuScreen::PAUSE).unwrap().can_mark);
        assert!(!show.take_mark());

        show.commands.push(MenuCommand::Mark);
        frame(&mut show, &mut clock);
        assert!(!show.controls.is_paused(), "a mark goes on with the run");
        assert!(show.take_mark());
        assert!(!show.take_mark(), "heard once");

        // No stage stands a run here: one as a stage would, three steps in.
        let option = CombatOption::Run {
            scenario: "ward-court".to_owned(),
            start: sapphire_gameplay::replay::RunStart::default(),
            script: None,
            keep: None,
        };
        let mut combat = Combat::new(&option).expect("the run stands");
        for _ in 0..3 {
            combat.step(&mut |_: u64, _: &[ActorId]| TickActions::default());
        }
        show.shown.fight.combat = Some(combat);
        assert!(show.take_ended_runs().is_empty(), "the run goes on");
        show.finish().unwrap();
        let runs = show.take_ended_runs();
        assert_eq!(runs.len(), 1, "the quit ends the run, which is kept");
        assert_eq!((runs[0].replay.ticks(), runs[0].trail.ticks()), (3, 3), "as far as it got");
        assert!(show.take_ended_runs().is_empty());
    }

    /// Of everything a player chooses, auto-target's strength (M4 A1) and the timing assist (M4 A6) alone reach
    /// a run: every other setting changed leaves a fight's checksums and tables as they were, and each of those
    /// two moves its tables' hash.
    #[test]
    fn only_the_auto_target_strength_and_the_timing_assist_reach_a_run() {
        use game_ui::menus::{Flashes, HeldAction, HoldMode, SubtitleBackground, SubtitleSize, TextSize};
        use sapphire_gameplay::assist::TimingAssist;
        use sapphire_gameplay::targeting::AutoTarget;
        use sapphire_gameplay::{ActorId, TickActions};

        let run = |settings: &PlayerSettings| {
            let option = CombatOption::Fight { script: Some("fight-back".to_owned()), party: false };
            let mut combat = Combat::new(&option).expect("the fight stands");
            let mut sums = Vec::new();
            for _ in 0..120 {
                give_the_run(settings, &mut combat);
                combat.step(&mut |_: u64, _: &[ActorId]| TickActions::default());
                sums.push(combat.simulation().checksum());
            }
            (combat.simulation().tables_hash(), sums)
        };
        let mut other = PlayerSettings {
            language: "ja".to_owned(),
            size: "large".to_owned(),
            text_size: TextSize::Larger,
            shake: 0,
            flashes: Flashes::Reduced,
            camera_motion: 25,
            sound: 10,
            music: 20,
            effects: 30,
            voice: 40,
            mono: true,
            rumble: false,
            ..PlayerSettings::default()
        };
        other.subtitles.shown = false;
        other.subtitles.size = SubtitleSize::Larger;
        other.subtitles.background = SubtitleBackground::Solid;
        other.subtitles.speakers = false;
        for action in HeldAction::ALL {
            *other.holds.mode_mut(*action) = HoldMode::Toggle;
        }
        let normal = run(&PlayerSettings::default());
        assert_eq!(run(&other), normal, "presentation stays out of the run");
        let strong = run(&PlayerSettings { auto_target: AutoTarget::Strong, ..PlayerSettings::default() });
        assert_ne!(strong.0, normal.0, "the strength is in the run's tables");
        let assisted =
            run(&PlayerSettings { timing_assist: TimingAssist::Wide, ..PlayerSettings::default() });
        assert_ne!(assisted.0, normal.0, "the assist is in the run's tables");
    }

    #[test]
    fn what_the_player_chooses_reaches_the_hud_and_the_app_once() {
        let (mut show, mut clock) = fight();
        assert_eq!(show.take_changed_settings(), None);
        show.controls.set_paused(true);
        frame(&mut show, &mut clock);
        let menus = show.menus.as_mut().unwrap();
        menus.open(MenuScreen::named("settings"));
        frame(&mut show, &mut clock);
        // The hub's first rows are the language, the voices' (M6 U13a) and their pack (M6 U13b), the next opens
        // the display's page, whose first is the size.
        press(&mut show, &mut clock, Scancode::DOWN);
        press(&mut show, &mut clock, Scancode::DOWN);
        press(&mut show, &mut clock, Scancode::DOWN);
        press(&mut show, &mut clock, Scancode::RETURN);
        assert_eq!(show.take_changed_settings(), None, "a page opened");
        press(&mut show, &mut clock, Scancode::RETURN);
        let chosen = show.take_changed_settings().expect("a row stepped");
        assert_eq!(chosen.scale(), SIZES[2].1, "normal steps to large");
        assert_eq!(show.take_changed_settings(), None, "once");
        let hud = show.shown.hud.as_ref().unwrap();
        assert_eq!(hud.scale(), SIZES[2].1);
        // The text's size reaches the HUD's numbers, and the flashes the fight's screen effects (M4 A2).
        let fight = &show.shown.fight.show;
        assert_eq!((hud.text_scale(), fight.effect_scale()), (1.0, sapphire_render::EffectScale::FULL));
        press(&mut show, &mut clock, Scancode::DOWN);
        press(&mut show, &mut clock, Scancode::RETURN);
        assert_eq!(show.take_changed_settings().expect("the text stepped").text_size.scale(), 1.25);
        assert_eq!(show.shown.hud.as_ref().unwrap().text_scale(), 1.25);
        for _ in 0..2 {
            press(&mut show, &mut clock, Scancode::DOWN);
        }
        press(&mut show, &mut clock, Scancode::RETURN);
        let reduced = sapphire_render::EffectScale {
            flash_swing: sapphire_render::EffectScale::SAFE_FLASH_SWING,
            motion: 1.0,
        };
        assert_eq!(show.shown.fight.show.effect_scale(), reduced);
    }

    /// The Voice pack row's presses reach the app once each (M6 U13b): to download, one press fetches; installed,
    /// the second deletes; built in, neither.
    #[test]
    fn the_voice_packs_fetch_and_delete_reach_the_app_once() {
        use game_ui::menus::VoicePack;
        let (mut show, mut clock) = fight();
        show.controls.set_paused(true);
        frame(&mut show, &mut clock);
        show.menus.as_mut().unwrap().open(MenuScreen::named("settings"));
        frame(&mut show, &mut clock);
        // The language, the voices', then their pack.
        press(&mut show, &mut clock, Scancode::DOWN);
        press(&mut show, &mut clock, Scancode::DOWN);
        press(&mut show, &mut clock, Scancode::RETURN);
        assert!(!show.take_fetch_voices() && !show.take_delete_voices(), "built in");
        show.set_voice_pack(VoicePack::Download { megabytes: 48 });
        press(&mut show, &mut clock, Scancode::RETURN);
        assert!(show.take_fetch_voices(), "the press is the confirm");
        assert!(!show.take_fetch_voices(), "once");
        show.set_voice_pack(VoicePack::Held { megabytes: 48 });
        press(&mut show, &mut clock, Scancode::RETURN);
        assert!(!show.take_delete_voices(), "the first press asks again");
        press(&mut show, &mut clock, Scancode::RETURN);
        assert!(show.take_delete_voices(), "the second deletes");
        assert!(!show.take_delete_voices() && !show.take_fetch_voices(), "once");
    }

    #[test]
    fn the_hud_document_says_what_the_fight_says() {
        let (mut show, mut clock) = fight();
        let hud = show.shown.hud.as_mut().unwrap();
        hud.follow_devices(false, false);
        frame(&mut show, &mut clock);
        let menus = show.menus.as_mut().unwrap();
        assert!(menus.model_mut::<HudModel>(MenuScreen::HUD).unwrap().touch, "a phone has a pause button");
        let hud = show.shown.hud.as_mut().unwrap();
        hud.follow_devices(false, true);
        frame(&mut show, &mut clock);
        let menus = show.menus.as_mut().unwrap();
        assert!(!menus.model_mut::<HudModel>(MenuScreen::HUD).unwrap().touch, "a pad has its own");
    }

    /// The HUD names a foe only once the fight has one, and gives an objective only where the run has one: the
    /// arena's own with no game, and none from a game's flow, which names none (M4 X1). A new game's HUD said
    /// "Skeleton Warrior" and "Defeat the enemy" at the Gate Square, from the model's defaults.
    #[test]
    fn the_hud_names_only_what_the_run_has() {
        let hud = |show: &mut GameShow| {
            let model = show.menus.as_mut().unwrap().model_mut::<HudModel>(MenuScreen::HUD).unwrap();
            (model.has_enemy, model.has_objective)
        };
        let (mut show, mut clock) = fight();
        frame(&mut show, &mut clock);
        assert_eq!(
            hud(&mut show),
            (false, true),
            "no foe before the fight has one, and the arena's objective"
        );

        let document = FlowDocument::from_ron(include_str!("../../../content/game.flow.ron")).unwrap();
        let registry = FlagRegistry::from_ron(include_str!("../../../content/flags.ron")).unwrap();
        let registered = registry.flags.iter().map(|flag| Name::new(flag)).collect();
        let game = Game::new(FlowContent { document, registered }, GameSetup::default()).unwrap();
        let mut show = undrawn().with_game(game);
        let mut clock = 0;
        frame(&mut show, &mut clock);
        show.choose(FlowCommand::NewGame);
        frame(&mut show, &mut clock);
        assert!(is_open(&show, MenuScreen::HUD), "a new game plays");
        assert_eq!(hud(&mut show), (false, false), "no foe, and the flow gives no objective");
    }

    #[test]
    fn a_newer_save_offers_only_explicit_temporary_play() {
        use game_ui::menus::MenuModel;
        use sapphire_save::ProgressStore;
        use std::fs;

        #[derive(bevy_reflect::TypePath, serde::Serialize, serde::Deserialize)]
        #[type_path = "sapphire::game"]
        #[type_name = "Progress"]
        struct Next(u8);
        impl sapphire_reflect::Versioned for Next {
            const VERSION: u32 = 3;
        }
        let dir = std::env::temp_dir().join(format!("game_flow-newer-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let next = ProgressStore::new(&dir, "progress", |path, bytes| fs::write(path, bytes));
        next.write(&next.snapshot(&Next(3)).unwrap()).unwrap();
        let store = crate::progress::progress_store(&dir, |_, _| panic!("temporary play cannot write"));
        let document = FlowDocument::from_ron(include_str!("../../../content/game.flow.ron")).unwrap();
        let registry = FlagRegistry::from_ron(include_str!("../../../content/flags.ron")).unwrap();
        let registered = registry.flags.iter().map(|flag| Name::new(flag)).collect();
        let setup = GameSetup { store: Some(store), ..GameSetup::default() };
        let game = Game::new(FlowContent { document, registered }, setup).unwrap();
        let mut show = undrawn().with_game(game);
        show.follow_flow();
        let title = show.menus.as_mut().unwrap().model_mut::<MenuModel>(MenuScreen::TITLE).unwrap();
        assert_eq!(title.save_notice, "title-tagline-newer");
        assert_eq!(title.new_game, "title-new-temporary");
        assert!(!title.can_continue);
        assert!(show.choose_unattended(FlowCommand::Continue).is_err());
        assert!(show.choose_unattended(FlowCommand::NewGame).is_err());
        show.choose(FlowCommand::NewGame);
        assert!(!show.game().unwrap().flow().can_continue());
        let hud = show.menus.as_mut().unwrap().model_mut::<HudModel>(MenuScreen::HUD).unwrap();
        assert!(hud.has_banner && hud.banner == "hud-banner-unsaved");
        show.finish().unwrap();
        assert_eq!(next.load().unwrap().unwrap().value.0, 3);
        fs::remove_dir_all(dir).unwrap();
    }

    /// An update with no room says so on the title, and how much to free, for as long as the show stands. Whatever the
    /// save has to say comes first, and the new game's row says what it did.
    #[test]
    fn the_title_says_an_update_had_no_room_unless_the_save_has_something_to_say() {
        use crate::game::SaveStatus;
        use game_ui::menus::MenuModel;

        let document = FlowDocument::from_ron(include_str!("../../../content/game.flow.ron")).unwrap();
        let registry = FlagRegistry::from_ron(include_str!("../../../content/flags.ron")).unwrap();
        let registered = registry.flags.iter().map(|flag| Name::new(flag)).collect();
        let game = Game::new(FlowContent { document, registered }, GameSetup::default()).unwrap();
        let (mut show, mut clock) = (undrawn().with_game(game), 0);
        frame(&mut show, &mut clock);
        let notice = |show: &mut GameShow| {
            let title = show.menus.as_mut().unwrap().model_mut::<MenuModel>(MenuScreen::TITLE).unwrap();
            (title.save_notice.clone(), title.new_game.clone(), title.update_room_megabytes)
        };
        assert_eq!(notice(&mut show), (String::new(), String::new(), 0));
        show.set_room_short(Some(48_000_001));
        for _ in 0..2 {
            frame(&mut show, &mut clock);
            assert_eq!(notice(&mut show), ("title-tagline-update-room".to_owned(), String::new(), 49));
        }

        for status in [
            SaveStatus::Ready,
            SaveStatus::Recovered,
            SaveStatus::Incompatible,
            SaveStatus::Damaged,
            SaveStatus::Newer,
            SaveStatus::Unreadable,
            SaveStatus::Failed,
        ] {
            for retry in [false, true] {
                show_save(status, retry, None, show.menus.as_mut().unwrap());
                let (of_the_save, new_game, _) = notice(&mut show);
                show_save(status, retry, Some(48_000_001), show.menus.as_mut().unwrap());
                let nothing_to_say = status == SaveStatus::Ready && !retry;
                assert_eq!(of_the_save.is_empty(), nothing_to_say, "{status:?}, {retry}");
                let shown = if nothing_to_say { "title-tagline-update-room".to_owned() } else { of_the_save };
                assert_eq!(notice(&mut show), (shown, new_game, 49), "{status:?}, {retry}");
            }
        }
    }

    #[test]
    fn suspending_during_the_guides_thanks_keeps_the_answer_without_another_step() {
        use game_combat::dialogue::DialogueRunner;
        use sapphire_dialogue::DialogueDocument;
        use std::fs;
        use std::sync::Arc;

        let document = FlowDocument::from_ron(include_str!("../../../content/game.flow.ron")).unwrap();
        let registry = FlagRegistry::from_ron(include_str!("../../../content/flags.ron")).unwrap();
        let registered = registry.flags.iter().map(|flag| Name::new(flag)).collect();
        let guide =
            DialogueDocument::from_ron(include_str!("../../../content/dialogue/ward_guide.dialogue.ron"))
                .unwrap();
        let guide = guide
            .cook(&registry, |source| sapphire_bytecode::cook(source).map(drop).map_err(|e| e.to_string()))
            .unwrap();
        let dir = std::env::temp_dir().join(format!("game_flow-guide-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let store = crate::progress::progress_store(&dir, |path, bytes| fs::write(path, bytes));
        let setup = GameSetup { store: Some(store.clone()), ..GameSetup::default() };
        let mut game = Game::new(FlowContent { document, registered }, setup).unwrap();
        let combat = Combat::new(&game.first_run()).unwrap();
        let mut show = undrawn().with_game(game);
        show.shown.fight.attach_combat(Some(combat));
        show.shown.fight.dialogue = DialogueRunner::new(vec![Arc::new(guide)]);
        show.choose(FlowCommand::NewGame);
        show.open_dialogue(DialogueId::from_raw(0)).unwrap();
        show.commands.push(MenuCommand::DialogueNext);
        show.update_menus(Timestamp::from_nanos(1));
        let before = show.game().unwrap().stats().saves.asked;
        show.commands.push(MenuCommand::DialogueChose(0));
        show.update_menus(Timestamp::from_nanos(2));
        assert!(show.shown.fight.dialogue.is_open());
        show.leave_foreground();
        assert_eq!(show.game().unwrap().stats().saves.asked, before + 1);
        let flags = store.load().unwrap().unwrap().value.flags.flags;
        for flag in ["ward_lit", "met_guide"] {
            assert!(flags.contains(&(Name::new(flag).as_u64(), 1)), "{flag}");
        }
        fs::remove_dir_all(dir).unwrap();
    }

    /// What's pressed at a run the wipe is covering isn't the next run's: only a press made once steps run is.
    #[test]
    fn a_press_while_the_flow_holds_the_steps_never_reaches_one() {
        let document = FlowDocument::from_ron(include_str!("../../../content/game.flow.ron")).unwrap();
        let registry = FlagRegistry::from_ron(include_str!("../../../content/flags.ron")).unwrap();
        let registered = registry.flags.iter().map(|flag| Name::new(flag)).collect();
        let game = Game::new(FlowContent { document, registered }, GameSetup::default()).unwrap();
        let mut show = undrawn().with_game(game);
        let mut clock = 0;
        frame(&mut show, &mut clock);
        show.choose(FlowCommand::NewGame);
        frame(&mut show, &mut clock);
        press(&mut show, &mut clock, Scancode::J);
        assert!(!show.holds_step());
        assert_eq!(show.controls.next_actions(0.0).buttons, Buttons::LIGHT, "play reads its press");
        assert_eq!(show.controls.next_actions(0.0).buttons, Buttons::NONE);

        press(&mut show, &mut clock, Scancode::ESCAPE);
        show.choose(FlowCommand::ToTitle);
        frame(&mut show, &mut clock);
        assert!(show.fight_open && !show.controls.is_paused(), "the wipe hasn't covered the fight");
        press(&mut show, &mut clock, Scancode::J);
        assert!(show.holds_step());
        assert_eq!(show.controls.next_actions(0.0).buttons, Buttons::NONE);
    }

    /// A button held as something in the run takes the steps is held after it. As a restart takes them it isn't:
    /// the run it stands would read it as a press. A conversation holds them here, before its panel is up to take
    /// the input too, as a cutscene or a trip does.
    #[test]
    fn a_held_button_goes_on_through_a_held_step_but_not_into_another_run() {
        let document = FlowDocument::from_ron(include_str!("../../../content/game.flow.ron")).unwrap();
        let registry = FlagRegistry::from_ron(include_str!("../../../content/flags.ron")).unwrap();
        let registered = registry.flags.iter().map(|flag| Name::new(flag)).collect();
        let greeting = DialogueDocument::from_ron(
            r#"(type:"sapphire::dialogue::DialogueDocument",version:2,
            data:(start:"ask",nodes:[
            (name:"ask",say:(speaker:"dialogue-guide-name",line:"dialogue-guide-ask"))
            ]))"#,
        );
        let greeting = greeting.unwrap().cook(&registry, |_| Ok(())).unwrap();
        let game = Game::new(FlowContent { document, registered }, GameSetup::default()).unwrap();
        let mut show = undrawn().with_game(game);
        let mut clock = 0;
        frame(&mut show, &mut clock);
        show.choose(FlowCommand::NewGame);
        frame(&mut show, &mut clock);
        show.handle_event(&key(clock + 1, Scancode::LEFT_SHIFT, true));
        frame(&mut show, &mut clock);
        assert!(!show.holds_step());
        assert_eq!(show.controls.next_actions(0.0).buttons, Buttons::DODGE);

        let option = CombatOption::Fight { script: None, party: false };
        let fight = &mut show.shown.fight;
        fight.attach_combat(Some(Combat::new(&option).unwrap()));
        fight.dialogue = DialogueRunner::new(vec![Arc::new(greeting)]);
        fight.dialogue.open(DialogueId::from_raw(0), fight.combat.as_mut().unwrap()).unwrap();
        assert!(show.holds_step());
        assert_eq!(show.controls.next_actions(0.0).buttons, Buttons::DODGE, "still held");

        // The player falls, and the flow's restart takes the steps, with nothing else let go.
        show.shown.fight.dialogue = DialogueRunner::default();
        assert!(!show.holds_step());
        let game = show.game.as_mut().unwrap();
        game.command(FlowCommand::Pause);
        game.command(FlowCommand::ToTitle);
        assert!(show.holds_step());
        assert_eq!(show.controls.next_actions(0.0).buttons, Buttons::NONE);
    }

    /// An attack held since before the ultimate isn't pressed again when its cinematic gives the input back: the
    /// steps beneath read nothing, so the one after would find it newly down.
    #[test]
    fn a_button_held_through_an_ultimate_is_no_press_after_it() {
        let (mut show, mut clock) = fight();
        let option = CombatOption::Fight { script: None, party: false };
        show.shown.fight.attach_combat(Some(Combat::new(&option).unwrap()));
        let step = |show: &mut GameShow| {
            assert!(!show.holds_step());
            read_bindings(show.shown.fight.combat.as_mut(), &mut show.controls.source(0.0), PLAYER);
        };
        for scancode in [Scancode::J, Scancode::Q] {
            show.handle_event(&key(clock + 1, scancode, true));
            frame(&mut show, &mut clock);
            // Past the attack's own steps, so the ultimate starts as it's pressed.
            for _ in 0..if scancode == Scancode::J { 60 } else { 1 } {
                step(&mut show);
            }
        }
        let playing =
            |show: &GameShow| show.shown.fight.combat.as_ref().unwrap().simulation().timeline_steps_held();
        assert!(playing(&show) > 0, "the ultimate's cinematic plays");
        while playing(&show) > 0 {
            frame(&mut show, &mut clock);
            step(&mut show);
        }
        let controls = |show: &GameShow| {
            let combat = show.shown.fight.combat.as_ref().unwrap();
            combat.simulation().actor(combat.cast()[0]).unwrap().controls
        };
        step(&mut show);
        assert_eq!(controls(&show).pressed(), Buttons::NONE, "nobody pressed anything");
        show.handle_event(&key(clock + 1, Scancode::J, false));
        frame(&mut show, &mut clock);
        step(&mut show);
        show.handle_event(&key(clock + 1, Scancode::J, true));
        frame(&mut show, &mut clock);
        step(&mut show);
        assert_eq!(controls(&show).pressed(), Buttons::LIGHT, "pressed again, it counts");
    }

    /// An attack held across the court's threshold isn't pressed again after the gate's cutscene. Its beat stands
    /// the player at the checkpoint, where the run has read nothing yet, so the step after would find it newly down.
    #[test]
    fn a_button_held_into_a_beats_checkpoint_is_no_press_after_its_cutscene() {
        let (mut show, mut clock) = short_of_the_gate(Vec::new());
        for scancode in [Scancode::W, Scancode::J] {
            show.handle_event(&key(clock + 1, scancode, true));
        }
        let pressed = |show: &GameShow| {
            let combat = show.shown.fight.combat.as_ref().unwrap();
            combat.simulation().actor(combat.cast()[0]).unwrap().controls.pressed()
        };
        let step = |show: &mut GameShow| {
            assert!(!show.holds_step());
            read_bindings(show.shown.fight.combat.as_mut(), &mut show.controls.source(0.0), PLAYER);
            show.follow_game_step();
        };
        frame(&mut show, &mut clock);
        step(&mut show);
        assert_eq!(pressed(&show), Buttons::LIGHT, "the press itself");
        for _ in 0..600 {
            if flow_state(&show) != FlowState::Playing {
                break;
            }
            frame(&mut show, &mut clock);
            step(&mut show);
        }
        assert_eq!(flow_state(&show), FlowState::Cutscene { beat: 0 }, "the court's cutscene plays");
        // With no stage holding the run, its next step ends the cutscene.
        frame(&mut show, &mut clock);
        step(&mut show);
        assert_ne!(flow_state(&show), FlowState::Cutscene { beat: 0 });
        assert_eq!(pressed(&show), Buttons::NONE, "nobody pressed anything");
    }

    /// A restart's wipe holds the steps before it covers, so the fight under it draws on its latest one, not back
    /// and forth between its last two as the frames' alphas go round.
    #[test]
    fn a_fight_under_a_restarts_wipe_draws_on_its_latest_step() {
        let document = FlowDocument::from_ron(include_str!("../../../content/game.flow.ron")).unwrap();
        let registry = FlagRegistry::from_ron(include_str!("../../../content/flags.ron")).unwrap();
        let registered = registry.flags.iter().map(|flag| Name::new(flag)).collect();
        let game = Game::new(FlowContent { document, registered }, GameSetup::default()).unwrap();
        let mut show = undrawn().with_game(game);
        let mut clock = 0;
        frame(&mut show, &mut clock);
        show.choose(FlowCommand::NewGame);
        frame(&mut show, &mut clock);
        assert!(!show.holds_step());
        assert_eq!(show.shown.fight.show.alpha_of_fighters(0.25), 0.25, "played, it draws between its steps");

        let game = show.game.as_mut().unwrap();
        game.command(FlowCommand::Pause);
        game.command(FlowCommand::ToTitle);
        assert!(show.holds_step());
        assert_eq!(show.shown.fight.show.alpha_of_fighters(0.25), 1.0);
    }

    /// Paused, let go on and paused again under a restart's wipe, the way to the title still goes there, and what's
    /// chosen on it is acted on, whichever run the wipe stood.
    #[test]
    fn a_title_reached_from_a_pause_under_a_wipe_takes_its_choices() {
        for chosen in [FlowCommand::Continue, FlowCommand::NewGame] {
            let document = FlowDocument::from_ron(include_str!("../../../content/game.flow.ron")).unwrap();
            let registry = FlagRegistry::from_ron(include_str!("../../../content/flags.ron")).unwrap();
            let registered = registry.flags.iter().map(|flag| Name::new(flag)).collect();
            let game = Game::new(FlowContent { document, registered }, GameSetup::default()).unwrap();
            let mut show = undrawn().with_game(game);
            let mut clock = 0;
            let state = |show: &GameShow| show.game().unwrap().flow().state();
            frame(&mut show, &mut clock);
            for command in [FlowCommand::NewGame, FlowCommand::Pause, FlowCommand::ToTitle] {
                show.choose(command);
            }
            let wipe = |show: &mut GameShow, clear| show.game.as_mut().unwrap().wipe(true, clear);
            assert!(wipe(&mut show, false).is_some() && wipe(&mut show, true).is_none());
            frame(&mut show, &mut clock);
            assert!(show.on_title());
            // Over the saved run, a new game restarts, and the wipe uncovers the fight.
            show.choose(FlowCommand::NewGame);
            assert!(wipe(&mut show, false).is_some());
            frame(&mut show, &mut clock);
            assert!(!show.on_title());
            for paused in [true, false, true] {
                press(&mut show, &mut clock, Scancode::ESCAPE);
                assert_eq!(show.controls.is_paused(), paused);
            }
            show.choose(FlowCommand::ToTitle);
            frame(&mut show, &mut clock);
            assert!(show.on_title() && !show.controls.is_paused());
            show.choose(chosen);
            assert!(wipe(&mut show, true).is_none());
            let wanted = if chosen == FlowCommand::NewGame {
                FlowState::Playing
            } else {
                // The run that stands is a new game's, so the save's stands in its place.
                FlowState::Restarting { run: Run::Saved, then: After::Playing, covered: false }
            };
            assert_eq!(state(&show), wanted);
        }
    }

    /// A pause during a zone trip stops the trip's wipe where it is, covering or not, so the pause's screens draw
    /// over it: what to press shows. Once they're gone the wipe is over everything again.
    #[test]
    fn a_pause_during_a_trip_shows_over_its_wipe() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let (mut show, mut clock) = fight();
        let document = std::fs::read_to_string(root.join("content/ui/zone_wipe.ui.ron")).unwrap();
        let assets = ScreenAssets {
            documents: vec![UiDocument::from_document(&document).unwrap()],
            tables: vec![StringTable { locale: "en".to_owned(), ..StringTable::default() }],
            fonts: Vec::new(),
        };
        show.shown.wipe_trips(ZoneWipe::new(assets, show.atlas.clone()).unwrap());
        // A replay's zone entry starts a trip with no stage to take it.
        let path = root.join("tests/replays/zone-trip.sreplay");
        let combat = Combat::new(&CombatOption::Replay { path, to_end: true }).unwrap();
        show.shown.fight.attach_combat(Some(combat));
        while !show.shown.fight.holds_step() {
            let combat = show.shown.fight.combat.as_mut().unwrap();
            assert!(combat.ticks_left() != Some(0), "the replay took no trip");
            combat.step(&mut |_: u64, _: &[ActorId]| TickActions::NEUTRAL);
        }
        assert!(show.shown.fight.show.trip_phase().is_some());

        // The slats drawn, and the quads over them.
        let slats = |show: &mut GameShow| {
            let mut list = UiDrawList::default();
            show.draw_interface(SIZE, &mut list);
            let (width, height) = (SIZE.0 as f32, SIZE.1 as f32 / 6.0);
            let slat = |quad: &sapphire_ui::UiQuad| {
                (quad.axis_x, quad.axis_y, quad.color[3]) == ([width, 0.0], [0.0, height], 255)
            };
            let last = list.quads.iter().rposition(slat).expect("the wipe draws");
            (list.quads.iter().filter(|quad| slat(quad)).count(), list.quads.len() - 1 - last)
        };
        for _ in 0..60 {
            show.shown.wipe.as_mut().unwrap().follow(Some(WipeAsk::Cover), 1.0 / 60.0);
            show.draw_interface(SIZE, &mut UiDrawList::default());
        }
        assert!(show.shown.wipe.as_ref().unwrap().covered());
        assert_eq!(slats(&mut show), (6, 0), "the wipe covers the fight and its HUD");

        show.controls.set_paused(true);
        frame(&mut show, &mut clock);
        frame(&mut show, &mut clock);
        assert!(is_open(&show, MenuScreen::PAUSE));
        let (count, over) = slats(&mut show);
        assert_eq!(count, 6);
        assert!(over > 0, "the wipe hides the pause");

        show.controls.set_paused(false);
        for _ in 0..3 {
            frame(&mut show, &mut clock);
        }
        assert!(!is_open(&show, MenuScreen::PAUSE));
        assert_eq!(slats(&mut show), (6, 0));
    }

    /// A restart ends the old run a frame before the next stands. The app leaving in between pauses the next.
    #[test]
    fn the_app_leaving_between_a_restarts_wipe_s_runs_still_pauses() {
        let (mut show, mut clock) = fight();
        let option = CombatOption::Fight { script: None, party: false };
        show.run_standing = Some(RunStanding::Standing(Box::new(Combat::new(&option).unwrap())));
        assert!(show.shown.fight.combat.is_none());
        show.leave_foreground();
        frame(&mut show, &mut clock);
        assert!(show.controls.is_paused() && is_open(&show, MenuScreen::PAUSE));
    }

    /// A conversation open as the player leaves for the title goes with its run, though the next one doesn't
    /// stand: over the title nothing would answer it, or it would answer into a run that's over.
    #[test]
    fn a_run_that_doesnt_stand_leaves_no_conversation_over_the_title() {
        for ended in [false, true] {
            let greeting = conversation(
                r#"(type:"sapphire::dialogue::DialogueDocument",version:2,
                data:(start:"ask",nodes:[
                (name:"ask",say:(speaker:"dialogue-guide-name",line:"dialogue-guide-ask"))
                ]))"#,
            );
            let (mut show, mut clock) = at_the_gates_cutscene(vec![greeting]);
            show.open_dialogue(DialogueId::from_raw(0)).unwrap();
            frame(&mut show, &mut clock);
            assert!(is_open(&show, MenuScreen::DIALOGUE));
            let lines = show.shown.fight.dialogue.lines_shown();
            show.choose(FlowCommand::Pause);
            show.choose(FlowCommand::ToTitle);
            assert!(show.game.as_mut().unwrap().wipe(true, false).is_some(), "a run to stand");
            if ended {
                show.shown.fight.combat = None;
            }
            show.run_didnt_stand("no room to record it");
            show.follow_flow();
            for _ in 0..3 {
                frame(&mut show, &mut clock);
            }
            assert_eq!(flow_state(&show), FlowState::Retry);
            assert!(!is_open(&show, MenuScreen::DIALOGUE), "over the title, the old run ended: {ended}");
            assert!(show.on_title() && !show.panel.is_up() && show.beat_dialogue.is_none());
            assert_eq!(show.shown.fight.dialogue.lines_shown(), lines, "a voice's key is never used twice");
        }
    }

    /// The conversation in `text`, cooked over the content's flags.
    fn conversation(text: &str) -> Arc<Dialogue> {
        let registry = FlagRegistry::from_ron(include_str!("../../../content/flags.ron")).unwrap();
        let cooked = DialogueDocument::from_ron(text).unwrap().cook(&registry, |source| {
            sapphire_bytecode::cook(source).map(drop).map_err(|error| error.to_string())
        });
        Arc::new(cooked.unwrap())
    }

    /// A game's show, drawn once, with the player at the court's checkpoint, a walk short of its threshold, and
    /// its clock. The run has `conversations`.
    fn short_of_the_gate(conversations: Vec<Arc<Dialogue>>) -> (GameShow, u64) {
        let document = FlowDocument::from_ron(include_str!("../../../content/game.flow.ron")).unwrap();
        let registry = FlagRegistry::from_ron(include_str!("../../../content/flags.ron")).unwrap();
        let registered = registry.flags.iter().map(|flag| Name::new(flag)).collect();
        let mut game = Game::new(FlowContent { document, registered }, GameSetup::default()).unwrap();
        let mut combat = Combat::new(&game.first_run()).unwrap();
        combat.return_to_checkpoint("court").unwrap();
        let mut show = undrawn().with_game(game);
        let mut clock = 0;
        frame(&mut show, &mut clock);
        show.shown.fight.attach_combat(Some(combat));
        show.shown.fight.dialogue = DialogueRunner::new(conversations);
        show.choose(FlowCommand::NewGame);
        (show, clock)
    }

    /// [`short_of_the_gate`], walked on until the court's gate starts its cutscene.
    fn at_the_gates_cutscene(conversations: Vec<Arc<Dialogue>>) -> (GameShow, u64) {
        let (mut show, clock) = short_of_the_gate(conversations);
        for _ in 0..240 {
            if flow_state(&show) != FlowState::Playing {
                break;
            }
            walk_out(&mut show);
        }
        assert_eq!(flow_state(&show), FlowState::Cutscene { beat: 0 }, "the court's cutscene plays");
        (show, clock)
    }

    fn flow_state(show: &GameShow) -> FlowState {
        show.game().unwrap().flow().state()
    }

    /// A step of the run and the flow, the player walking back out of the court's checkpoint through its
    /// threshold.
    fn walk_out(show: &mut GameShow) {
        let mut walk = |_: u64, cast: &[ActorId]| {
            let stick = Stick::new(0, 127);
            let mut actions = TickActions::NEUTRAL;
            actions.set(cast[0], ActorActions { stick, ..ActorActions::NEUTRAL }).unwrap();
            actions
        };
        show.shown.fight.combat.as_mut().unwrap().step(&mut walk);
        show.follow_game_step();
        show.follow_triggers();
    }

    /// A trigger's conversation waits for play: the trigger that starts the court's fight starts its beat's
    /// cutscene on the same step. It opens once the cutscene and the beat's own conversation are over.
    #[test]
    fn a_triggers_conversation_waits_for_play() {
        let guide = conversation(include_str!("../../../content/dialogue/ward_guide.dialogue.ron"));
        let greeting = conversation(
            r#"(type:"sapphire::dialogue::DialogueDocument",version:2,
            data:(start:"ask",opens_on:"court_entered",nodes:[
            (name:"ask",say:(speaker:"dialogue-guide-name",line:"dialogue-guide-ask"))
            ]))"#,
        );
        let (mut show, _) = at_the_gates_cutscene(vec![guide, greeting]);
        assert!(!show.shown.fight.dialogue.is_open(), "over the cutscene");
        // With no stage holding the run, its next step ends the cutscene, and the guide speaks.
        walk_out(&mut show);
        assert_eq!(flow_state(&show), FlowState::Dialogue { beat: 1 });
        assert_eq!(show.shown.fight.dialogue.open_dialogue(), Some(DialogueId::from_raw(0)));
        for _ in 0..8 {
            show.commands.extend([MenuCommand::DialogueNext, MenuCommand::DialogueChose(0)]);
            show.update_menus(Timestamp::from_nanos(1));
        }
        assert_eq!(flow_state(&show), FlowState::Playing);
        assert!(!show.shown.fight.dialogue.is_open());
        walk_out(&mut show);
        assert_eq!(show.shown.fight.dialogue.open_dialogue(), Some(DialogueId::from_raw(1)), "it kept");
    }

    fn mouse_button(clock: u64, at: Vec2, down: bool) -> Event {
        Event::MouseButton(MouseButtonEvent {
            timestamp: Timestamp::from_nanos(clock),
            window: WindowId::from_raw(1),
            button: MouseButton::Left,
            down,
            clicks: 1,
            x: at.x,
            y: at.y,
        })
    }

    fn mouse_motion(clock: u64, to: Vec2, by: Vec2) -> Event {
        Event::MouseMotion(MouseMotionEvent {
            timestamp: Timestamp::from_nanos(clock),
            window: WindowId::from_raw(1),
            x: to.x,
            y: to.y,
            dx: by.x,
            dy: by.y,
        })
    }

    /// A cutscene lets the pointer go for the HUD's skip, which a click then reaches, and nothing the mouse does
    /// meanwhile is the fight's: not the click, which would swing on the step after, nor the way to it, which
    /// would turn the camera.
    #[test]
    fn a_cutscene_gives_the_mouse_to_its_skip_and_not_to_the_fight() {
        let (mut show, mut clock) = at_the_gates_cutscene(Vec::new());
        assert!(show.holds_pointer(), "until a frame offers the skip");
        frame(&mut show, &mut clock);
        assert!(!show.holds_pointer(), "the skip's there to click");
        // Drawn once more, for its layout.
        frame(&mut show, &mut clock);
        let skip = {
            let tree = show.menus().unwrap().tree(MenuScreen::HUD).unwrap();
            let skip = tree.find("skip").unwrap();
            assert!(tree.is_visible(skip));
            tree.screen_rect(skip).center()
        };

        show.handle_event(&mouse_motion(clock + 1, skip, Vec2::new(300.0, -200.0)));
        show.handle_event(&mouse_button(clock + 2, skip, true));
        show.handle_event(&mouse_button(clock + 3, skip, false));
        clock += SETTLE;
        let now = Timestamp::from_nanos(clock);
        let menus = show.menus.as_mut().unwrap();
        menus.update(now);
        let asked: Vec<MenuCommand> = menus.take_commands().collect();
        assert_eq!(asked, [MenuCommand::Skip]);
        show.commands.extend(asked);
        show.update_menus(now);
        show.follow_input(now);
        assert_eq!(show.controls.look(), Vec2::ZERO, "the camera stays");
        assert!(!show.holds_step(), "with no stage's timeline, the next step is the run's");
        assert_eq!(show.controls.next_actions(0.0).buttons, Buttons::NONE, "and swings at nothing");

        // The cutscene ends, and the beat's conversation with it: the pointer's the fight's again.
        walk_out(&mut show);
        assert_eq!(flow_state(&show), FlowState::Playing);
        show.handle_event(&mouse_motion(clock + 1, skip, Vec2::new(50.0, 0.0)));
        frame(&mut show, &mut clock);
        assert!(show.holds_pointer());
        assert_eq!(show.controls.look(), Vec2::ZERO, "the cursor moved before it was held");
        show.handle_event(&mouse_motion(clock + 1, skip, Vec2::new(50.0, 0.0)));
        show.handle_event(&mouse_button(clock + 2, skip, true));
        frame(&mut show, &mut clock);
        assert_ne!(show.controls.look(), Vec2::ZERO);
        assert_eq!(show.controls.next_actions(0.0).buttons, Buttons::LIGHT);
    }

    /// A press made in a cutscene is at nothing, also in one that's skipped before another step comes to forget it.
    #[test]
    fn a_press_just_before_a_skip_never_reaches_the_fight() {
        let (mut show, mut clock) = at_the_gates_cutscene(Vec::new());
        // Two frames with no step.
        press(&mut show, &mut clock, Scancode::J);
        show.commands.push(MenuCommand::Skip);
        frame(&mut show, &mut clock);
        assert!(!show.holds_step());
        assert_eq!(show.controls.next_actions(0.0).buttons, Buttons::NONE);

        press(&mut show, &mut clock, Scancode::J);
        assert_eq!(show.controls.next_actions(0.0).buttons, Buttons::LIGHT, "one after it does");
    }

    /// A conversation lets the pointer go for its rows, which a click chooses as a finger's tap does. None of it
    /// is the fight's, which has the pointer again once the conversation's over.
    #[test]
    fn a_conversation_gives_the_mouse_to_its_answers() {
        let guide = conversation(include_str!("../../../content/dialogue/ward_guide.dialogue.ron"));
        let (mut show, mut clock) = at_the_gates_cutscene(vec![guide]);
        walk_out(&mut show);
        assert_eq!(flow_state(&show), FlowState::Dialogue { beat: 1 });
        assert!(!show.holds_pointer(), "from the step it opens on");
        // On to the question, then "not now".
        for row in ["next", "third"] {
            // Drawn twice: the panel opens, then it's laid out and settled.
            frame(&mut show, &mut clock);
            frame(&mut show, &mut clock);
            assert!(!show.holds_pointer());
            let tree = show.menus().unwrap().tree(MenuScreen::DIALOGUE).unwrap();
            let at = tree.screen_rect(tree.find(row).unwrap()).center();
            show.handle_event(&mouse_motion(clock + 1, at, Vec2::new(300.0, -200.0)));
            show.handle_event(&mouse_button(clock + 2, at, true));
            show.handle_event(&mouse_button(clock + 3, at, false));
            frame(&mut show, &mut clock);
            assert_eq!(show.controls.look(), Vec2::ZERO, "the camera stays");
        }
        assert!(!show.shown.fight.dialogue.is_open(), "answered");
        assert_eq!(flow_state(&show), FlowState::Playing);
        assert!(show.holds_pointer());
        assert_eq!(show.controls.next_actions(0.0).buttons, Buttons::NONE, "no click swings");
    }

    /// A pause over a cutscene, asked for or as focus goes, has the pointer free before, through and after it. A
    /// button held as the cutscene began is still let go in it.
    #[test]
    fn a_pause_over_a_cutscene_never_takes_the_pointer() {
        let (mut show, mut clock) = at_the_gates_cutscene(Vec::new());
        show.handle_event(&mouse_button(clock + 1, Vec2::ZERO, true));
        frame(&mut show, &mut clock);
        assert!(show.controls.next_actions(0.0).buttons.contains(Buttons::LIGHT));
        show.handle_event(&mouse_button(clock + 1, Vec2::ZERO, false));
        frame(&mut show, &mut clock);
        assert_eq!(show.controls.next_actions(0.0).buttons, Buttons::NONE);

        show.handle_event(&Event::Window {
            timestamp: Timestamp::from_nanos(clock + 1),
            window: WindowId::from_raw(1),
            event: WindowEvent::FocusLost,
        });
        show.controls.set_paused(true);
        frame(&mut show, &mut clock);
        assert!(matches!(flow_state(&show), FlowState::Paused { .. }) && !show.holds_pointer());
        show.handle_event(&key(clock + 1, Scancode::ESCAPE, true));
        for _ in 0..3 {
            frame(&mut show, &mut clock);
            assert!(!show.holds_pointer());
        }
        assert_eq!(flow_state(&show), FlowState::Cutscene { beat: 0 });
        assert!(!show.controls.is_paused());

        // Paused again as it ends: the pause has the pointer, then the fight.
        walk_out(&mut show);
        show.controls.set_paused(true);
        frame(&mut show, &mut clock);
        assert!(!show.holds_pointer());
        show.controls.set_paused(false);
        frame(&mut show, &mut clock);
        assert_eq!(flow_state(&show), FlowState::Playing);
        assert!(show.holds_pointer());
    }

    #[test]
    fn playback_starts_again_on_a_replacement_device_without_a_save() {
        let document = FlowDocument::from_ron(include_str!("../../../content/game.flow.ron")).unwrap();
        let registry = FlagRegistry::from_ron(include_str!("../../../content/flags.ron")).unwrap();
        let registered = registry.flags.iter().map(|flag| Name::new(flag)).collect();
        let setup = GameSetup { replay: Some("run.sreplay".into()), ..GameSetup::default() };
        let game = Game::new(FlowContent { document, registered }, setup).unwrap();
        let mut show = undrawn().with_game(game);
        show.play_waits = true;
        show.reload_from(&Reload {
            settings: PlayerSettings::default(),
            unsaved: None,
            run: true,
            played: false,
            notice: false,
            pending: None,
            picture: Saved::None,
            publishing: None,
        });
        show.play_ready();
        assert_eq!(show.game().unwrap().flow().state(), FlowState::Playing);
        assert_eq!(show.game().unwrap().stats().saves.asked, 0);
    }

    /// While play waits for what the boot left to warm on the title (M4 C7), the title's new game, a chosen
    /// continue and an asked-for fight are held, not dropped or taken early, and each is taken once it's built.
    #[test]
    fn the_title_holds_play_until_its_warm_up_is_built() {
        let game = || {
            let document = FlowDocument::from_ron(include_str!("../../../content/game.flow.ron")).unwrap();
            let registry = FlagRegistry::from_ron(include_str!("../../../content/flags.ron")).unwrap();
            let registered = registry.flags.iter().map(|flag| Name::new(flag)).collect();
            Game::new(FlowContent { document, registered }, GameSetup::default()).unwrap()
        };
        let state = |show: &GameShow| show.game().unwrap().flow().state();

        // The title's row, pressed.
        let mut show = undrawn().with_game(game());
        show.play_waits = true;
        let mut clock = 0;
        frame(&mut show, &mut clock);
        press(&mut show, &mut clock, Scancode::RETURN);
        frame(&mut show, &mut clock);
        assert!(show.on_title() && matches!(state(&show), FlowState::Title { .. }), "{:?}", state(&show));
        assert_eq!(show.held, Some(HeldPlay::Command(FlowCommand::NewGame)));
        show.play_ready();
        assert!(!show.play_waits() && !show.on_title(), "the held new game is taken");
        assert_eq!(state(&show), FlowState::Playing);
        frame(&mut show, &mut clock);
        assert!(is_open(&show, MenuScreen::HUD));

        // A script's choice.
        let mut show = undrawn().with_game(game());
        show.play_waits = true;
        frame(&mut show, &mut clock);
        show.choose(FlowCommand::NewGame);
        assert!(show.on_title() && matches!(state(&show), FlowState::Title { .. }));
        show.play_ready();
        assert_eq!(state(&show), FlowState::Playing);

        // A show on a new device, going back where the lost one's run was.
        let mut show = undrawn().with_game(game());
        show.play_waits = true;
        frame(&mut show, &mut clock);
        let reload = Reload {
            settings: PlayerSettings::default(),
            unsaved: None,
            run: true,
            played: false,
            notice: false,
            pending: None,
            picture: Saved::None,
            publishing: None,
        };
        show.reload_from(&reload);
        assert_eq!(show.held, Some(HeldPlay::Reload(Box::new(reload))));
        show.play_ready();
        assert_eq!(show.held, None, "taken: its continue, with no save here, stays on the title");

        // A show with no game's flow.
        let (mut show, mut clock) = self::show();
        show.play_waits = true;
        show.open_fight();
        frame(&mut show, &mut clock);
        assert!(show.on_title() && show.shown.hud.is_none());
        show.play_ready();
        assert!(!show.on_title() && show.shown.hud.is_some());

        // Nothing waits unless the boot asked.
        let (show, _) = self::show();
        assert!(!show.play_waits());
    }

    /// A game's own bindings are what its show reads, and a document that lacks what combat reads stops it,
    /// saying what's missing.
    #[test]
    fn a_games_bindings_play_its_show() {
        let own = sapphire_controls::DEFAULT_BINDINGS.replace("source: Key(J)", "source: Key(U)");
        let documents = FightDocuments {
            bindings: Some(sapphire_serialize::from_ron(&own).expect("reads")),
            ..FightDocuments::shipped()
        };
        let mut show = GameShow::new(documents, screens(), PlayerSettings::default())
            .expect("they hold what combat reads");
        let light = |show: &mut GameShow, scancode, at| {
            show.controls.handle_event(&key(at, scancode, true));
            show.controls.update(Timestamp::from_nanos(at));
            show.controls.next_actions(0.0).buttons.contains(Buttons::LIGHT)
        };
        assert!(!light(&mut show, Scancode::J, 1), "the shipped key does nothing");
        assert!(light(&mut show, Scancode::U, 2), "its own does");

        let mut lacking: InputBindings =
            sapphire_serialize::from_ron(sapphire_controls::DEFAULT_BINDINGS).expect("reads");
        lacking.contexts.retain(|context| context.name != sapphire_controls::PAUSE_CONTEXT);
        let documents = FightDocuments { bindings: Some(lacking), ..FightDocuments::shipped() };
        let refused =
            GameShow::new(documents, screens(), PlayerSettings::default()).err().expect("it can't pause");
        assert!(refused.to_string().contains(sapphire_controls::PAUSE_CONTEXT), "{refused}");
    }

    /// The fight's HUD opens laid out by the game's design.
    #[test]
    fn a_games_design_lays_its_hud_out() {
        let mut documents = FightDocuments::shipped();
        documents.hud.dodge.offset = [-30.0, -150.0];
        // Every offset is from the corner's place, the attack's own among them (M6 W26 moves it in).
        let attack = Vec2::from(documents.hud.attack.offset);
        let mut show =
            GameShow::new(documents, screens(), PlayerSettings::default()).expect("the bindings parse");
        show.open_fight();
        let hud = show.shown.hud.as_mut().expect("it's open");
        let metrics = sapphire_ui::UiMetrics::new(Vec2::new(874.0, 402.0), sapphire_ui::Insets::default());
        let _ = hud.update(Timestamp::from_nanos(1), metrics);
        let layout = hud.layout();
        assert_eq!(layout.dodge.center, layout.attack.center - attack + Vec2::new(-30.0, -150.0));
    }
}
