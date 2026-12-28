//! The weather pane (M6 Y8): a weather library and the zone whose plan names it, scrubbed through a day on the
//! look-dev stage a sandbox capture stands on (`sapphire_stage::lookdev::stand`, the look pane's), which the viewport
//! draws ([`crate::viewport`]) while the library is the current document: the day's strip of the zone's schedule
//! (each slot's choices and weights, the state it picks on the plan's day 0 by its seed, the changes between them in
//! world seconds), the state and shares at the scrub, where the pane stands (a weather region, an atmosphere volume,
//! or nowhere in particular), and the documents' own handles: with the library current, a state's groups and its
//! partial day (the look pane's curves, [`Editor::day_ui`]); with the zone current, its slots' weights and its
//! regions, listed, selected on the zone's view (T9's markers and gizmo) and added.
//!
//! Every edit is the current document's, by [`Command::Begin`], [`Command::SetProperty`] and [`Command::End`], or
//! [`Command::AddWeatherRegion`], one step of undo each. How the stage shows is the pane's: [`Command::WeatherScrub`],
//! [`Command::WeatherShot`], [`Command::WeatherTier`], [`Command::WeatherStand`] and [`Command::WeatherDay`]. Nothing
//! cooks: the stage takes the library and the plan as they read now.
//!
//! Eye adaptation's preview (M6 V4, [`Command::WeatherAdaptation`]): off by default, so the stage shows what the
//! capture command the pane prints does; on, the stage runs it where the tier has it, and the readout prints, at the
//! scrub, the scene's exposed log-mean, the offset the eye settles at within its band and the offset the stage drew.
//! V5's cover adds its preview here when it lands.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use egui::{Color32, RichText, Sense, Stroke, Ui, pos2, vec2};
use sapphire_assets::AssetId;
use sapphire_document::zone::edit_with_colliders;
use sapphire_document::{Document, PropertyPath, Refused};
use sapphire_render::DebugView;
use sapphire_render::color_vision::{COLOR_VISION, ColorVision};
use sapphire_render::debug_view::DEBUG_VIEW;
use sapphire_render::quality::TierId;
use sapphire_stage::scene::TownLook;
use sapphire_tod::weather::{WeatherDocument, WeatherState};
use sapphire_tod::{DAY_HOURS, TodTimeline};
use sapphire_world::weather::WeatherSetup;
use sapphire_zone::ZoneDocument;

use super::Editor;
use super::look::{DayCurves, Hold, KeyHold, clock};
use crate::commands::{Command, Picked};
use crate::look::{LookShot, LookShown};
use crate::weather::{Band, Scrubbed, Stand, StandKind, WeatherView, beside, normal, setup, strip};

/// The pane's state: how the stage shows, what it follows, and what a person has hold of.
#[derive(Debug, Default)]
pub(super) struct WeatherPanel {
    pub(super) view: WeatherView,
    /// The zone whose plan the pane follows: the last one current that names a library.
    zone: Option<AssetId>,
    /// The state of the library the pane edits, by place: the one a library with no zone scrubs all day.
    state: usize,
    /// The key of the picked state's partial day the curves have hold of.
    keys: KeyHold,
    /// The library and plan as they last read, read again only when what they're read from moves.
    read: Option<Read>,
    /// What the stage shows at the scrub, made again only when the read or the view moves.
    shown: Option<Shown>,
}

/// What the pane works on, by document: the library (open, or only named by the zone) and the zone.
#[derive(Clone, Debug, PartialEq)]
struct Pair {
    /// The library's file, and the open document of it, if it's open.
    library: (PathBuf, Option<AssetId>),
    zone: Option<AssetId>,
}

/// What a library and a zone's plan read as, and the revisions they read at.
#[derive(Debug)]
struct Read {
    pair: Pair,
    revisions: (Option<u64>, Option<u64>),
    disk: Option<blake3::Hash>,
    states: Result<Arc<WeatherDocument>, String>,
    /// The zone's plan over the library: `None` with no zone, or one with no plan.
    setup: Result<Option<WeatherSetup>, String>,
}

#[derive(Debug)]
struct Shown {
    view: WeatherView,
    state: usize,
    revisions: (Option<u64>, Option<u64>),
    /// The look of the volume it stands in, and the revision of its open document, if that's open.
    over: Option<(PathBuf, Option<u64>)>,
    /// That look's file as it was read, while it isn't open.
    disk: Option<blake3::Hash>,
    scrubbed: Result<Arc<Scrubbed>, String>,
    look: Option<Arc<TownLook>>,
}

impl WeatherPanel {
    /// The library named by the zone, and the look of the volume the scrub stands in, can change on disk while they
    /// have no document revision.
    pub(super) fn poll_files(&mut self) {
        // The look shown is kept: a scrub that doesn't read stays on the last that did.
        if let Some(shown) = &mut self.shown
            && let Some((look, None)) = &shown.over
            && hash_of(look) != shown.disk
        {
            shown.over = None;
        }
        let Some(read) = self.read.as_ref().filter(|read| read.pair.library.1.is_none()) else { return };
        if read.disk != hash_of(&read.pair.library.0) {
            self.read = None;
            self.shown = None;
        }
    }
}

/// A file's text, hashed: `None` where it can't be read.
fn hash_of(path: &Path) -> Option<blake3::Hash> {
    std::fs::read_to_string(path).ok().map(|text| blake3::hash(text.as_bytes()))
}

/// What a drag of a weight or a region's number is in the history.
const EDIT_WEIGHT: &str = "weigh a slot's choice";
const MOVE_REGION: &str = "move a weather region";

impl Editor {
    /// How the weather pane shows the stage.
    #[must_use]
    pub fn weather_view(&self) -> &WeatherView {
        &self.weather.view
    }

    pub(super) fn weather_keys(&mut self) -> &mut KeyHold {
        &mut self.weather.keys
    }

    /// Whether the weather pane's curves hold a key being dragged.
    pub(super) fn weather_holds_a_key(&self) -> bool {
        self.weather.keys.dragging.is_some()
    }

    /// Selecting a zone is a command. Rendering the pane must never affect a recording.
    pub(super) fn follow_weather_zone(&mut self) {
        if let Some(id) = self.current
            && self
                .documents
                .get::<ZoneDocument>(id)
                .and_then(Document::last_good)
                .is_some_and(|zone| zone.weather_plan.is_some())
        {
            self.weather.zone = Some(id);
        }
        if self.weather.zone.is_some_and(|id| self.documents.path(id).is_none()) {
            self.weather.zone = None;
        }
    }

    pub(super) fn followed_weather_zone(&self) -> Option<AssetId> {
        self.weather.zone
    }

    /// The library the pane works on and the zone whose plan names it: with a library current, it and the zone the
    /// pane followed if that still names it, else the first open zone that does; with a zone current whose plan names
    /// a library, that zone and its library, open or not.
    fn weather_pair(&self) -> Option<Pair> {
        let current = self.current?;
        let library_of = |documents: &sapphire_document::DocumentSet, zone: AssetId| -> Option<PathBuf> {
            let plan = documents.get::<ZoneDocument>(zone)?.last_good()?.weather_plan.as_ref()?;
            Some(beside(documents.path(zone)?, &plan.states))
        };
        if self.documents.get::<WeatherDocument>(current).is_some() {
            let path = normal(self.documents.path(current)?);
            let names = |zone: AssetId| library_of(&self.documents, zone).is_some_and(|named| named == path);
            let zone = self
                .weather
                .zone
                .filter(|zone| names(*zone))
                .or_else(|| self.documents.ids().find(|zone| names(*zone)));
            return Some(Pair { library: (path, Some(current)), zone });
        }
        let path = library_of(&self.documents, current)?;
        let open = self.documents.ids().find(|id| {
            self.documents.get::<WeatherDocument>(*id).is_some()
                && self.documents.path(*id).is_some_and(|open| normal(open) == path)
        });
        Some(Pair { library: (path, open), zone: Some(current) })
    }

    /// The library and plan as they read now, refreshed by revision or a change on disk.
    fn weather_read(&mut self, pair: Pair) -> &Read {
        let revision =
            |id: Option<AssetId>| id.and_then(|id| self.documents.any(id)).map(|file| file.revision());
        let revisions = (revision(pair.library.1), revision(pair.zone));
        let fresh =
            self.weather.read.as_ref().is_some_and(|read| read.pair == pair && read.revisions == revisions);
        if !fresh {
            let mut disk = None;
            let states = match pair.library.1.and_then(|id| self.documents.get::<WeatherDocument>(id)) {
                Some(open) => open
                    .last_good()
                    .map(|states| Arc::new(states.clone()))
                    .ok_or_else(|| "the weather library has never read".to_owned()),
                None => std::fs::read_to_string(&pair.library.0)
                    .map_err(|error| error.to_string())
                    .and_then(|text| {
                        disk = Some(blake3::hash(text.as_bytes()));
                        WeatherDocument::from_ron(&text).map_err(|error| error.to_string())
                    })
                    .map(Arc::new)
                    .map_err(|why| format!("{}: {why}", pair.library.0.display())),
            };
            let zone =
                pair.zone.and_then(|id| self.documents.get::<ZoneDocument>(id)).and_then(Document::last_good);
            let setup = match (&states, zone) {
                (Ok(states), Some(zone)) => {
                    states.to_ron().map_err(|error| error.to_string()).and_then(|text| setup(zone, &text))
                }
                (Err(why), Some(_)) => Err(why.clone()),
                (_, None) => Ok(None),
            };
            // Two different zones or libraries can have identical revision numbers.
            if self.weather.read.as_ref().is_some_and(|read| read.pair != pair) {
                self.weather.shown = None;
            }
            self.weather.read = Some(Read { pair, revisions, states, setup, disk });
        }
        self.weather.read.as_ref().expect("just read")
    }

    /// What the stage shows at the scrub, made again only when the library, the plan or the view moves: the plan's
    /// states and shares there, or with no plan the state picked in the pane, all day; and the volume's look over the
    /// town where the pane stands in one.
    fn weather_scrubbed(&mut self) -> Option<&Shown> {
        let pair = self.weather_pair()?;
        let zone = pair.zone;
        let read = self.weather_read(pair);
        let revisions = read.revisions;
        let (view, state) = (self.weather.view.clone(), self.weather.state);
        let over = self.volume_shown(zone, &view);
        let fresh = self.weather.shown.as_ref().is_some_and(|shown| {
            shown.view == view && shown.state == state && shown.revisions == revisions && shown.over == over
        });
        if !fresh {
            let read = self.weather.read.as_ref().expect("just read");
            // Before it's read: a change between the two is read twice rather than missed.
            let disk = over.as_ref().filter(|(_, open)| open.is_none()).and_then(|(look, _)| hash_of(look));
            let scrubbed = scrub(&self.documents, read, zone, &view, state).map(Arc::new);
            let look = scrubbed.as_ref().ok().map(|scrubbed| Arc::new(scrubbed.town_look()));
            // A scrub that doesn't read keeps the stage on the last look that did.
            let look = look.or_else(|| self.weather.shown.as_ref().and_then(|shown| shown.look.clone()));
            self.weather.shown = Some(Shown { view, state, revisions, over, disk, scrubbed, look });
        }
        self.weather.shown.as_ref()
    }

    /// The look of the volume `view` stands in, in `zone`, and the revision of its open document, if it's open: an
    /// edit of the look on the look pane shows here when it's next current.
    fn volume_shown(&self, zone: Option<AssetId>, view: &WeatherView) -> Option<(PathBuf, Option<u64>)> {
        let id = zone?;
        let document = self.documents.get::<ZoneDocument>(id)?.last_good()?;
        let Ok(Stand::Volume { look, .. }) =
            Stand::resolve(document, self.documents.path(id)?, view.stand.as_deref(), view.stand_kind)
        else {
            return None;
        };
        let open =
            self.documents.ids().find(|id| self.documents.path(*id).is_some_and(|open| normal(open) == look));
        let revision = open.and_then(|open| self.documents.any(open)).map(|file| file.revision());
        Some((look, revision))
    }

    /// What the viewport shows while a weather library is the current document: the look-dev town at the scrub, at
    /// the pane's shot and tier.
    pub(super) fn weather_shown(&mut self) -> Option<LookShown> {
        let current = self.current?;
        self.documents.get::<WeatherDocument>(current)?;
        let view = self.weather.view.look_view();
        let shown = self.weather_scrubbed()?;
        let note = shown.scrubbed.as_ref().err().map(|why| format!("The scrub doesn't read: {why}"));
        let look = shown.look.clone().unwrap_or_else(|| Arc::new(TownLook::default()));
        Some(LookShown { view, look, note, effect: None, character: game_combat::playable::KIND })
    }

    /// The scrub's states and shares, as the stage shows them while the library is current (M6 Y8): what a test holds
    /// a capture's flags to.
    pub fn weather_scrub(&mut self) -> Option<Result<Arc<Scrubbed>, String>> {
        self.weather_scrubbed().map(|shown| shown.scrubbed.clone())
    }

    /// The sandbox's flags for a capture of the scrub, or why the pane prints none (M6 Y8); `None` while nothing
    /// scrubs or the scrub doesn't read.
    pub fn weather_capture(&mut self) -> Option<Result<Vec<String>, String>> {
        let scrubbed = self.weather_scrubbed()?.scrubbed.clone().ok()?;
        let view = self.weather.view.clone();
        Some(self.capture_of(&scrubbed, &view))
    }

    /// Whether eye adaptation's reading of the stage at `view` is still to come (M6 V4): the stage hasn't drawn the
    /// view and look the pane shows, or nothing it has drawn since is read back. None with the preview off.
    fn eye_to_come(&self, view: &WeatherView) -> bool {
        let look = self.weather.shown.as_ref().and_then(|shown| shown.look.clone());
        let look = look.unwrap_or_else(|| Arc::new(TownLook::default()));
        self.viewport.adaptation_to_come(&view.look_view(), &look)
    }

    /// The sandbox's flags for `scrubbed` at `view`, or why there are none: the library isn't the presets the sandbox
    /// was built with, eye adaptation's preview draws an offset no flag reproduces or hasn't been read back to say
    /// whether it does, or the look of the volume it stands in has edits its file hasn't, which `--day` would miss.
    /// The library is asked first, since saving the look wouldn't make a command of it.
    fn capture_of(&self, scrubbed: &Scrubbed, view: &WeatherView) -> Result<Vec<String>, String> {
        let args = scrubbed.sandbox_args(view).ok_or_else(|| {
            "--weather-state names the presets the sandbox was built with, and this library differs from them."
                .to_owned()
        })?;
        adapted_away(view, self.viewport.adaptation(), self.eye_to_come(view))?;
        let mut args = args;
        args.extend(view_flags(DEBUG_VIEW.get(), COLOR_VISION.get()));
        if let Some((look, _)) = &scrubbed.over {
            let unsaved = self.documents.ids().any(|id| {
                self.documents.path(id).is_some_and(|open| normal(open) == *look)
                    && self.documents.is_dirty(id)
            });
            if unsaved {
                let name = look
                    .file_name()
                    .map_or_else(|| look.display().to_string(), |name| name.to_string_lossy().into_owned());
                return Err(format!(
                    "--day reads {name} from its file, which hasn't its edits: save it first."
                ));
            }
        }
        Ok(args)
    }

    /// What [`Command::WeatherState`] does: picks the library's state by its name, letting go of the last one's key.
    pub(super) fn weather_state(&mut self, name: &str) {
        let Some(pair) = self.weather_pair() else {
            return self.refuse("no weather library is open, or named by the current zone's plan");
        };
        let found = match &self.weather_read(pair).states {
            Ok(states) => Ok(states.states().iter().position(|state| state.name == name)),
            Err(why) => Err(format!("the weather library doesn't read: {why}")),
        };
        let found = match found {
            Ok(found) => found,
            Err(why) => return self.refuse(why),
        };
        match found {
            Some(index) if index != self.weather.state => {
                self.weather.state = index;
                self.weather.keys = KeyHold::default();
            }
            Some(_) => {}
            None => self.refuse(format!("the weather library has no state {name:?}")),
        }
    }

    /// What [`Command::WeatherStand`] does: stands where the zone the pane follows names, or nowhere in particular.
    pub(super) fn weather_stand(&mut self, name: Option<&str>, kind: Option<StandKind>) {
        let mut selected = None;
        if let Some(name) = name {
            let zone = self.weather_pair().and_then(|pair| pair.zone);
            let found = zone.and_then(|id| {
                let zone = self.documents.get::<ZoneDocument>(id)?.last_good()?;
                Some(Stand::resolve(zone, self.documents.path(id)?, Some(name), kind))
            });
            match found {
                None => {
                    return self
                        .refuse("no zone's plan names a weather library here, so there's nowhere to stand");
                }
                Some(Err(why)) => return self.refuse(why),
                Some(Ok(Stand::Region { .. })) => selected = Some(StandKind::Region),
                Some(Ok(Stand::Volume { .. })) => selected = Some(StandKind::Volume),
                Some(Ok(Stand::Nowhere)) => {}
            }
        }
        self.weather.view.stand_kind = selected;
        self.weather.view.stand = name.map(str::to_owned);
    }

    /// What [`Command::AddWeatherRegion`] does: a region of the current zone's plan, a sphere of 4 m about `at`.
    pub(super) fn add_weather_region(&mut self, name: &str, state: &str, at: [f32; 3]) {
        let Some(id) = self.current.filter(|id| self.documents.get::<ZoneDocument>(*id).is_some()) else {
            return self.refuse("no zone to add a weather region to");
        };
        if !self.take_typed() {
            return;
        }
        let [x, y, z] = at;
        let literal = format!(
            "(name: {name:?}, position: ({x:?}, {y:?}, {z:?}), shape: Sphere(radius: 4.0), state: {state:?})"
        );
        let list: PropertyPath = "weather_plan?.regions".parse().expect("a path");
        let result = edit_with_colliders(&mut self.documents, id, "add a weather region", |document| {
            let zone = document.as_any_mut().downcast_mut::<Document<ZoneDocument>>();
            let zone = zone.ok_or_else(|| Refused::ReadOnly("it isn't a zone".to_owned()))?;
            let Some(plan) = zone.value().and_then(|zone| zone.weather_plan.as_ref()) else {
                return Err(Refused::Document("the zone has no weather plan to add a region to".to_owned()));
            };
            if plan.regions.iter().any(|region| region.name == name) {
                return Err(Refused::Document(format!(
                    "the zone's plan has a weather region called {name:?}"
                )));
            }
            let at = plan.regions.len();
            zone.insert_literal("add a weather region", &list, at, &literal)
        });
        self.after_property_edit(Some(id), result.map(|_| ()).map_err(|error| error.to_string()));
    }

    pub(super) fn weather_panel(&mut self, ui: &mut Ui) {
        let Some(pair) = self.weather_pair() else {
            ui.label(
                "Open a weather library (.weather.ron), or a zone whose plan names one, to scrub its day.",
            );
            return;
        };
        let mut asked = Vec::new();
        let view = self.weather.view.clone();
        ui.horizontal_wrapped(|ui| {
            for shot in LookShot::ALL {
                if ui.selectable_label(view.shot == shot, shot.name()).clicked() {
                    asked.push(Command::WeatherShot(shot));
                }
            }
            ui.separator();
            for tier in TierId::ALL {
                if ui.selectable_label(view.tier == tier, tier.name()).clicked() {
                    asked.push(Command::WeatherTier(tier));
                }
            }
            ui.separator();
            let mut adaptation = view.adaptation;
            if ui.checkbox(&mut adaptation, "Eye adaptation").clicked() {
                asked.push(Command::WeatherAdaptation(adaptation));
            }
        });
        let zone_path = pair.zone.and_then(|id| self.documents.path(id)).map(Path::to_owned);
        let names = match &zone_path {
            Some(zone) => format!("{} over {}", file_name(zone), file_name(&pair.library.0)),
            None => format!(
                "{}, which no open zone's plan names: the state picked, all day",
                file_name(&pair.library.0)
            ),
        };
        ui.label(RichText::new(names).weak());
        let mut hour = view.hour;
        let slider =
            egui::Slider::new(&mut hour, 0.0..=DAY_HOURS - 1.0 / 60.0).text("scrub").fixed_decimals(2);
        if ui.add(slider).changed() {
            asked.push(Command::WeatherScrub(hour));
        }
        ui.horizontal(|ui| {
            let mut seconds = view.day_seconds;
            let drag =
                egui::DragValue::new(&mut seconds).range(1.0..=crate::weather::MOST_DAY_SECONDS).speed(10.0);
            if ui.add(drag).changed() {
                asked.push(Command::WeatherDay(seconds));
            }
            ui.label("seconds of world time a day");
        });
        self.weather_scrubbed();
        let read = self.weather.read.as_ref().expect("read with the scrub");
        let states = read.states.as_ref().ok().cloned();
        let setup = read.setup.as_ref().ok().and_then(Option::as_ref).cloned();
        let planned = read.setup.is_ok();
        if let Err(why) = &read.setup {
            ui.colored_label(Color32::from_rgb(255, 120, 110), format!("The plan doesn't read: {why}"));
        }
        if let (Some(states), Some(setup)) = (&states, &setup) {
            self.weather_strip(ui, states, setup, &view, &mut asked);
        }
        match self.weather.shown.as_ref().map(|shown| &shown.scrubbed) {
            Some(Ok(scrubbed)) => {
                readout(ui, scrubbed, &view, self.capture_of(scrubbed, &view));
                if view.adaptation {
                    adaptation_readout(ui, self.viewport.adaptation(), self.eye_to_come(&view));
                }
            }
            // A plan that doesn't read has said why above.
            Some(Err(why)) if planned => {
                ui.colored_label(Color32::from_rgb(255, 120, 110), format!("Nothing to show: {why}"));
            }
            _ => {}
        }
        if let (Some(id), Some(zone_path)) = (pair.zone, &zone_path) {
            self.stands_ui(ui, id, zone_path, &view, &mut asked);
        }
        let current = self.current;
        match (current, states) {
            (Some(current), Some(states)) if Some(current) == pair.library.1 => {
                self.states_ui(ui, current, &states, &mut asked);
            }
            (Some(current), states) if Some(current) == pair.zone => {
                self.plan_ui(ui, current, states.as_deref(), &mut asked);
            }
            _ => {}
        }
        for command in asked {
            self.act(command);
        }
    }

    /// The day's strip: each slot from its hour, coloured by the state it picks on day 0 and named, each change into a
    /// slot's state wedged over the seconds of world time it takes, and the scrub; a click scrubs there.
    fn weather_strip(
        &mut self,
        ui: &mut Ui,
        states: &WeatherDocument,
        setup: &WeatherSetup,
        view: &WeatherView,
        asked: &mut Vec<Command>,
    ) {
        let width = ui.available_width().max(120.0);
        let (rect, response) = ui.allocate_exact_size(vec2(width, 44.0), Sense::click());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 2.0, Color32::from_gray(20));
        let x_of = |hours: f32| rect.left() + rect.width() * hours / DAY_HOURS;
        let bands = strip(states, setup.plan.schedule(), view.day_seconds);
        for band in &bands {
            let span =
                egui::Rect::from_x_y_ranges(x_of(band.from)..=x_of(band.to), rect.top()..=rect.bottom());
            painter.rect_filled(span.shrink2(vec2(0.5, 0.0)), 0.0, state_color(band.state));
            let name = states.states().get(band.state).map_or("", |state| state.name.as_str());
            painter.text(
                span.left_top() + vec2(3.0, 3.0),
                egui::Align2::LEFT_TOP,
                name,
                egui::FontId::proportional(11.0),
                Color32::BLACK,
            );
            // The change in, over its hours of the pane's day.
            if let Some((_, hours)) = band.change {
                let wedge = vec![
                    pos2(x_of(band.from), rect.bottom()),
                    pos2(x_of((band.from + hours).min(DAY_HOURS)), rect.bottom()),
                    pos2(x_of(band.from), rect.bottom() - 14.0),
                ];
                painter.add(egui::Shape::convex_polygon(wedge, Color32::from_black_alpha(140), Stroke::NONE));
            }
        }
        let now = x_of(view.hour);
        painter.line_segment(
            [pos2(now, rect.top()), pos2(now, rect.bottom())],
            Stroke::new(1.5, Color32::WHITE),
        );
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, "Weather day"));
        if response.clicked()
            && let Some(at) = response.interact_pointer_pos()
        {
            let hours = ((at.x - rect.left()) / rect.width() * DAY_HOURS).clamp(0.0, DAY_HOURS - 1.0 / 60.0);
            asked.push(Command::WeatherScrub((hours * 60.0).round() / 60.0));
        }
        // What the strip can't show: another day's picks, and a change cut short by the next.
        ui.label(
            RichText::new("The plan's day 0: each slot shows the state its seed picks that day, so a weight shows only where it changes that pick.")
                .weak(),
        );
        if bands.iter().any(Band::outlasted) {
            ui.label(
                RichText::new("A change here outlasts its slot on this day's length: the scrub shows it as if each change finished first.")
                    .weak(),
            );
        }
    }

    /// Where the pane may stand: nowhere in particular, or in one of the zone's regions or volumes.
    fn stands_ui(
        &mut self,
        ui: &mut Ui,
        zone: AssetId,
        path: &Path,
        view: &WeatherView,
        asked: &mut Vec<Command>,
    ) {
        let Some(document) = self.documents.get::<ZoneDocument>(zone).and_then(Document::last_good) else {
            return;
        };
        let regions = document.weather_plan.iter().flat_map(|plan| &plan.regions);
        ui.horizontal_wrapped(|ui| {
            ui.label("Stand:");
            if ui.selectable_label(view.stand.is_none(), "Nowhere in particular").clicked() {
                asked.push(Command::WeatherStand(None));
            }
            let mut button = |kind, name: &str, label| {
                let selected = view.stand_kind == Some(kind) && view.stand.as_deref() == Some(name);
                if ui.selectable_label(selected, label).clicked() {
                    asked.push(Command::WeatherStandAt { kind, name: name.to_owned() });
                }
            };
            for region in regions {
                button(StandKind::Region, &region.name, format!("In {} ({})", region.name, region.state));
            }
            for volume in &document.volumes {
                let look = file_name(&beside(path, &volume.look));
                button(
                    StandKind::Volume,
                    &volume.name,
                    format!("In {} ({look} over the whole town at full strength)", volume.name),
                );
            }
        });
    }

    /// With the library current: its states to pick, and the picked one's numbers and partial day.
    fn states_ui(&mut self, ui: &mut Ui, id: AssetId, states: &WeatherDocument, asked: &mut Vec<Command>) {
        ui.separator();
        let count = states.states().len();
        // A state taken out of the library leaves the last picked, as the scrub clamps it, so a replay, which draws no
        // pane, shows the state the window did.
        if self.weather.state >= count {
            self.weather.state = count.saturating_sub(1);
        }
        ui.horizontal_wrapped(|ui| {
            for (index, state) in states.states().iter().enumerate() {
                if ui.selectable_label(self.weather.state == index, &state.name).clicked()
                    && self.weather.state != index
                {
                    asked.push(Command::WeatherState(state.name.clone()));
                }
            }
        });
        let index = self.weather.state;
        let state = &states.states()[index];
        egui::Grid::new("weather state").num_columns(2).show(ui, |ui| {
            for (name, path, value) in state_numbers(state) {
                ui.label(name);
                let mut value = value;
                let response = ui.add(egui::DragValue::new(&mut value).speed(0.01).max_decimals(3));
                self.number_gesture(&response, &format!("edit a state's {}", name.to_lowercase()), id);
                if response.changed() {
                    asked.push(Command::SetProperty {
                        path: format!("states[{index}].{path}"),
                        value: format!("{value:?}"),
                    });
                }
                ui.end_row();
            }
        });
        match &state.look {
            Some(look) => {
                ui.label(RichText::new("Its partial day, laid over the zone's under the volumes:").weak());
                let under = format!("states[{index}].look?.");
                let curves = DayCurves {
                    id,
                    day: look,
                    under: &under,
                    now: self.weather.view.hour,
                    hold: Hold::Weather,
                    label: "State curves",
                };
                self.day_ui(ui, &curves, asked);
            }
            None => {
                ui.label(RichText::new("It keys no look: the day shows as it is.").weak());
            }
        }
    }

    /// With the zone current: its slots' choices and weights, and its regions, each selected on the zone's view, moved
    /// by its numbers or the gizmo, and one added.
    fn plan_ui(
        &mut self,
        ui: &mut Ui,
        id: AssetId,
        states: Option<&WeatherDocument>,
        asked: &mut Vec<Command>,
    ) {
        let Some(path) = self.documents.path(id).map(Path::to_owned) else { return };
        let Some(plan) = self
            .documents
            .get::<ZoneDocument>(id)
            .and_then(Document::last_good)
            .and_then(|zone| zone.weather_plan.clone())
        else {
            return;
        };
        ui.separator();
        egui::Grid::new("weather slots").num_columns(3).show(ui, |ui| {
            for (slot, at) in plan.schedule.iter().enumerate() {
                for (choice, pick) in at.states.iter().enumerate() {
                    ui.label(if choice == 0 { format!("From {}", clock(at.from)) } else { String::new() });
                    ui.label(&pick.state);
                    let mut weight = pick.weight;
                    let response =
                        ui.add(egui::DragValue::new(&mut weight).range(1..=1_000).prefix("weight "));
                    self.number_gesture(&response, EDIT_WEIGHT, id);
                    if response.changed() {
                        asked.push(Command::SetProperty {
                            path: format!("weather_plan?.schedule[{slot}].states[{choice}].weight"),
                            value: weight.to_string(),
                        });
                    }
                    ui.end_row();
                }
            }
        });
        ui.label("Regions:");
        for region in &plan.regions {
            let key = format!("weather_plan?.regions[{:?}]", region.name);
            let picked = Picked { document: path.clone(), path: key.clone() };
            let held = key.parse::<PropertyPath>().ok();
            let selected = self
                .selection
                .iter()
                .any(|object| object.document == id && Some(&object.path) == held.as_ref());
            ui.horizontal(|ui| {
                if ui.selectable_label(selected, format!("{} ({})", region.name, region.state)).clicked() {
                    asked.push(Command::SelectObjects(vec![picked.clone()]));
                }
                for (axis, value) in region.position.iter().enumerate() {
                    let mut value = *value;
                    let response = ui.add(egui::DragValue::new(&mut value).speed(0.1).max_decimals(2));
                    self.number_gesture(&response, MOVE_REGION, id);
                    if response.changed() {
                        asked.push(Command::SetProperty {
                            path: format!("{key}.position[{axis}]"),
                            value: format!("{value:?}"),
                        });
                    }
                }
            });
        }
        let first = states.and_then(|states| states.states().first()).map(|state| state.name.clone());
        if let Some(state) = first
            && ui.button("Add a region").clicked()
        {
            let taken = |name: &str| plan.regions.iter().any(|region| region.name == name);
            let name = (1..).map(|n| format!("region-{n}")).find(|name| !taken(name)).expect("a free name");
            asked.push(Command::AddWeatherRegion { name, state, at: [0.0; 3] });
        }
    }
}

/// The scrub of `read` at `view`: the plan's, or with none the state picked, all day; standing where `view` says in
/// `zone`, the volume's look read where it stands in one.
fn scrub(
    documents: &sapphire_document::DocumentSet,
    read: &Read,
    zone: Option<AssetId>,
    view: &WeatherView,
    state: usize,
) -> Result<Scrubbed, String> {
    let states = read.states.clone()?;
    let Some(setup) = read.setup.clone()? else {
        let state = state.min(states.states().len().saturating_sub(1));
        let plan = sapphire_world::weather::WeatherPlan::always(state);
        return Ok(Scrubbed::at(states, &plan, view, &Stand::Nowhere, None));
    };
    let stand = match zone
        .and_then(|id| Some((documents.get::<ZoneDocument>(id)?.last_good()?, documents.path(id)?)))
    {
        Some((zone, path)) => Stand::resolve(zone, path, view.stand.as_deref(), view.stand_kind)?,
        None => Stand::Nowhere,
    };
    let over = match &stand {
        Stand::Volume { look, .. } => Some((look.clone(), volume_look(documents, look)?)),
        _ => None,
    };
    Ok(Scrubbed::at(setup.document, &setup.plan, view, &stand, over))
}

/// A volume's look at `path`: the open document's as it last read, else its file's.
fn volume_look(documents: &sapphire_document::DocumentSet, path: &Path) -> Result<TodTimeline, String> {
    let open = documents.ids().find_map(|id| {
        documents.path(id).filter(|open| normal(open) == path)?;
        documents.get::<TodTimeline>(id)?.last_good().cloned()
    });
    match open {
        Some(look) => Ok(look),
        None => std::fs::read_to_string(path)
            .map_err(|error| error.to_string())
            .and_then(|text| TodTimeline::from_ron(&text).map_err(|error| error.to_string()))
            .map_err(|why| format!("{}: {why}", path.display())),
    }
}

/// What the scrub shows: the states and their weights, the change's seconds, the shares, and the sandbox's flags for
/// a capture of it (`capture`) or why there are none.
fn readout(ui: &mut Ui, scrubbed: &Scrubbed, view: &WeatherView, capture: Result<Vec<String>, String>) {
    let name = |state: usize| scrubbed.states.states().get(state).map_or("?", |state| state.name.as_str());
    let blend = scrubbed.blend;
    let shows = match blend.live().collect::<Vec<_>>()[..] {
        [(from, outgoing), (to, incoming)] => {
            let seconds = scrubbed.states.seconds(from, to);
            format!(
                "{} going, {} coming at {incoming:.2} ({outgoing:.2} left) over {seconds} s of world time",
                name(from),
                name(to)
            )
        }
        [(state, _)] => name(state).to_owned(),
        _ => "the day as it is".to_owned(),
    };
    ui.label(format!("At {}: {shows}", clock(view.hour)));
    let shares = scrubbed.shares;
    ui.label(format!(
        "Shares on arriving: wetness {:.2}, puddles {:.2}, snow {:.2}, sand {:.2}, ice {:.2}",
        shares.wetness, shares.puddles, shares.snow, shares.sand, shares.ice
    ));
    let capture = match capture {
        Ok(args) => format!("A capture of it: sapphire_sandbox {} --capture <png>", args.join(" ")),
        Err(why) => format!("No sandbox command: {why}"),
    };
    ui.label(RichText::new(capture).weak());
}

/// Why the pane prints no capture while eye adaptation's preview is on and its stage drew an offset (M6 V4): a capture
/// starts at the authored exposure and steps from there, and no flag reproduces the pane's settle at once, so its
/// flags would draw another exposure than the stage shows. While a reading is still `to_come`, whether the stage
/// draws an offset isn't known yet, so the pane holds its command until one lands. With the preview off, at an
/// offset of 0, or on a tier without it (Mobile-Low, no reading and none to come), nothing.
fn adapted_away(
    view: &WeatherView,
    reading: Option<sapphire_render::AdaptationStats>,
    to_come: bool,
) -> Result<(), String> {
    if !view.adaptation {
        return Ok(());
    }
    if to_come {
        let why = "Eye adaptation's preview hasn't read the stage back yet, so the exposure it draws isn't known: \
                   wait for its reading. If none comes (the stage failed to stand or to draw, the device was lost, \
                   or it settled its most frames without one), turn it off to print a command.";
        return Err(why.to_owned());
    }
    match reading.filter(|reading| reading.offset_milli_ev != 0) {
        Some(reading) => Err(format!(
            "Eye adaptation's preview draws {:+.2} EV here, which no capture flag reproduces: turn it off to print \
             a command.",
            reading.offset()
        )),
        None => Ok(()),
    }
}

/// The sandbox's flags for the process's debug view and colour vision (`r.debug_view`, `r.color_vision`), which every
/// stage in the editor draws through whichever pane set them (the water pane's [`Command::WaterView`] among them), and
/// a capture only if it's told: by the names its `--debug-view` and `--color-vision` take. Nothing while they're off.
fn view_flags(view: DebugView, vision: ColorVision) -> Vec<String> {
    let mut flags = Vec::new();
    if view != DebugView::Off {
        flags.extend(["--debug-view".to_owned(), view.name().to_owned()]);
    }
    if vision != ColorVision::Off {
        flags.extend(["--color-vision".to_owned(), vision.name().to_owned()]);
    }
    flags
}

/// Eye adaptation at the scrub (M6 V4): where the scene's exposure stands against the key, the offset the eye
/// settles at within its band and the one the stage drew, that its reading is still `to_come`, or that the tier keeps
/// the authored exposure.
fn adaptation_readout(ui: &mut Ui, stats: Option<sapphire_render::AdaptationStats>, to_come: bool) {
    let ev = |milli: i32| f64::from(milli) / 1000.0;
    let line = match stats {
        Some(stats) => format!(
            "Eye adaptation: the scene reads {:+.2} EV exposed (key {:+.2}, dead band ±{:.2}); the eye settles at \
             {:+.2} EV within ±{:.2}, and drew {:+.2}",
            ev(stats.exposed_milli_ev),
            sapphire_render::ADAPTATION_KEY,
            sapphire_render::ADAPTATION_DEAD_BAND,
            ev(stats.wanted_milli_ev),
            sapphire_render::ADAPTATION_BAND,
            ev(stats.offset_milli_ev),
        ),
        None if to_come => "Eye adaptation: not read back yet".to_owned(),
        None => "Eye adaptation: none at this tier (Mobile-Low)".to_owned(),
    };
    ui.label(RichText::new(line).weak());
}

/// The numbers of `state` the pane edits, each with its path under the state, for the groups it has.
fn state_numbers(state: &WeatherState) -> Vec<(&'static str, &'static str, f32)> {
    let mut numbers = Vec::new();
    if let Some(falling) = state.precipitation {
        numbers.push(("Precipitation", "precipitation?.density", falling.density));
    }
    if let Some(wind) = state.wind {
        numbers.push(("Wind", "wind?.strength", wind.strength));
        numbers.push(("Gusts", "wind?.gustiness", wind.gustiness));
    }
    if let Some(lightning) = state.lightning {
        numbers.push(("Lightning a minute", "lightning?.per_minute", lightning.per_minute));
    }
    if let Some(accumulation) = state.accumulation {
        for (name, path, share) in [
            ("Wetness", "accumulation?.wetness?.target", accumulation.wetness),
            ("Puddles", "accumulation?.puddles?.target", accumulation.puddles),
            ("Snow", "accumulation?.snow?.target", accumulation.snow),
            ("Sand", "accumulation?.sand?.target", accumulation.sand),
            ("Ice", "accumulation?.ice?.target", accumulation.ice),
        ] {
            if let Some(share) = share {
                numbers.push((name, path, share.target));
            }
        }
    }
    if let Some(sea) = state.sea {
        numbers.push(("Sea", "sea?", sea));
    }
    numbers
}

/// A state's colour on the strip, by its place: light, so its name reads over it.
fn state_color(state: usize) -> Color32 {
    const COLORS: [Color32; 6] = [
        Color32::from_rgb(250, 226, 140),
        Color32::from_rgb(180, 190, 205),
        Color32::from_rgb(150, 190, 235),
        Color32::from_rgb(205, 170, 235),
        Color32::from_rgb(160, 220, 200),
        Color32::from_rgb(235, 180, 160),
    ];
    COLORS[state % COLORS.len()]
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(String::new, |name| name.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pane prints a capture only while what it would draw is what the stage shows (M6 V4): with eye adaptation's
    /// preview on and an offset drawn, or no reading landed yet to say, it says why not.
    #[test]
    fn an_adapted_stage_prints_no_capture() {
        let on = WeatherView { adaptation: true, ..WeatherView::default() };
        let off = WeatherView { adaptation: false, ..on.clone() };
        let closed = sapphire_render::AdaptationStats { offset_milli_ev: -420, ..Default::default() };
        let why = adapted_away(&on, Some(closed), false).expect_err("an offset no flag draws");
        assert!(why.contains("-0.42 EV") && why.contains("turn it off"), "{why}");
        assert_eq!(adapted_away(&off, Some(closed), false), Ok(()), "the preview off");
        let settled = sapphire_render::AdaptationStats { offset_milli_ev: 0, ..closed };
        assert_eq!(adapted_away(&on, Some(settled), false), Ok(()), "at the authored exposure");
        assert_eq!(adapted_away(&on, None, false), Ok(()), "no reading and none to come (Mobile-Low)");
        let why = adapted_away(&on, None, true).expect_err("a reading still to come");
        assert!(why.contains("hasn't read") && why.contains("turn it off"), "{why}");
        assert_eq!(adapted_away(&off, None, true), Ok(()), "the preview off, whatever's to come");
    }

    /// Sets the renderer's debug view and colour vision back to off when dropped, an assertion's unwinding too: the
    /// cvars are the process's.
    struct ViewOff;

    impl Drop for ViewOff {
        fn drop(&mut self) {
            // Off is always a value of each; a panic here, while unwinding, would abort the run.
            let _ = DEBUG_VIEW.set(DebugView::Off);
            let _ = COLOR_VISION.set(ColorVision::Off);
        }
    }

    /// A debug view or colour vision set for the whole process, as the water pane's `WaterView` sets one, draws on
    /// the weather pane's stage, so the printed capture names it by the sandbox's flags (Z3's fix); off, it names
    /// neither.
    #[test]
    fn a_process_wide_view_goes_into_the_capture() {
        let _off = ViewOff;
        let flags = || view_flags(DEBUG_VIEW.get(), COLOR_VISION.get());
        assert!(flags().is_empty(), "both off: {:?}", flags());
        DEBUG_VIEW.set(DebugView::WaterDepth).expect("a view");
        assert_eq!(flags(), ["--debug-view", "water-depth"]);
        let deuteranopia = ColorVision::from_name("deuteranopia").expect("a vision");
        COLOR_VISION.set(deuteranopia).expect("a vision");
        assert_eq!(flags(), ["--debug-view", "water-depth", "--color-vision", "deuteranopia"]);
        DEBUG_VIEW.set(DebugView::Off).expect("off");
        assert_eq!(flags(), ["--color-vision", "deuteranopia"]);
        // Each name is one the sandbox's flags read back.
        for view in DebugView::ALL.into_iter().filter(|view| *view != DebugView::Off) {
            assert_eq!(DebugView::from_name(view.name()), Some(view), "{view:?}");
        }
        for vision in ColorVision::ALL {
            assert_eq!(ColorVision::from_name(vision.name()), Some(vision), "{vision:?}");
        }
    }
}
