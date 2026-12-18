//! The weather pane's model (M6 Y8): a library of weather states (`.weather.ron`) and a zone's plan over it, scrubbed
//! through a day on the look-dev stage. The pane itself is `app::weather`; the stage is the look pane's
//! (`sapphire_stage::lookdev::stand`), the town running on the scrub's [`TownLook`], drawn by [`crate::viewport`].
//!
//! - **The scrub** is an hour of the plan's day 0 on a clock whose day takes [`WeatherView::day_seconds`] of world
//!   time: the state the schedule picks there (by the plan's seed), coming in over the one before it while the
//!   change from the slot's start runs, in world seconds ([`sapphire_world::weather::WeatherPlan::played`]); and the
//!   surfaces' shares as the world re-warms them on arriving at that hour (Y2's closed form over the plan's last six
//!   game hours, [`rewarm`]), so a scrub is a fresh arrival and never a jump of a played clock.
//! - **Where the pane stands** ([`Stand`]): nowhere in particular, outside every region; in a weather region, whose
//!   state shows settled over the schedule's; or in an atmosphere volume, whose look lies over the whole town at
//!   full strength, as `--day` lays a biome's (the volume's strength and blend are the zone's, not the pane's), the
//!   region it stands in, if any, over the schedule.
//! - **What a sandbox capture takes for the same:** `--look-dev <shot> --tier <tier> --time-of-day <hour>
//!   --weather-state <from>:<to>@<weight> --weather <wetness>,<puddles>,<snow>,<sand>,<ice>`, and `--day <the
//!   volume's look>` where the pane stands in one ([`Scrubbed::sandbox_args`]); only while the library is the presets
//!   the sandbox was built with, since `--weather-state` names those, and the volume's look is saved, since `--day`
//!   reads its file.
//! - **No zone:** a library with no zone naming it scrubs the state picked in the pane, all day.

use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use sapphire_look::Weather;
use sapphire_math::Vec3;
use sapphire_render::quality::TierId;
use sapphire_stage::scene::{TownLook, TownWeather};
use sapphire_tod::weather::{WeatherBlend, WeatherDocument, WeatherSchedule};
use sapphire_tod::{DAY_HOURS, TodTimeline};
use sapphire_world::weather::{WeatherClock, WeatherPlan, WeatherSetup, default_weather, rewarm};
use sapphire_zone::ZoneDocument;

use crate::look::{LookShot, LookView, Side};

/// A day of 24 minutes of world time: each hour a minute, so a 30 s change of state is half an hour of the strip.
pub const DAY_SECONDS: f32 = 1_440.0;
/// The longest day the pane's clock takes, in seconds of world time: a week.
pub const MOST_DAY_SECONDS: f32 = 604_800.0;

/// Weather regions and atmosphere volumes have separate namespaces.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub enum StandKind {
    Region,
    Volume,
}

/// How the weather pane shows the stage.
#[derive(Clone, Debug, PartialEq)]
pub struct WeatherView {
    pub shot: LookShot,
    pub tier: TierId,
    /// The scrub: hours since midnight of the plan's day 0, `0 ≤ hour < 24`.
    pub hour: f32,
    /// How many seconds of world time the pane's day takes, which a change of state's seconds are read against.
    pub day_seconds: f32,
    /// Where it stands: a region's or an atmosphere volume's name, or nowhere in particular.
    pub stand: Option<String>,
    /// None with no selection or for a legacy, unqualified name.
    pub stand_kind: Option<StandKind>,
    /// Eye adaptation's preview (M6 V4): the stage runs it, where the tier has it, and the pane prints its reading.
    /// Off by default, so the stage shows what the capture command it prints does.
    pub adaptation: bool,
}

impl Default for WeatherView {
    /// The hero shot on Desktop-High at 13:00, standing nowhere in particular, on a day of [`DAY_SECONDS`].
    fn default() -> Self {
        Self {
            shot: LookShot::Hero,
            tier: TierId::DesktopHigh,
            hour: 13.0,
            day_seconds: DAY_SECONDS,
            stand: None,
            stand_kind: None,
            adaptation: false,
        }
    }
}

impl WeatherView {
    /// The look pane's view of the stage at the scrub: what [`LookView::desc`] stands.
    #[must_use]
    pub fn look_view(&self) -> LookView {
        LookView {
            shot: self.shot,
            tier: self.tier,
            hour: self.hour,
            side: Side::Edited,
            adaptation: self.adaptation,
        }
    }
}

/// A day's length as the pane takes it: a number of seconds above 0, at most [`MOST_DAY_SECONDS`].
pub fn day_seconds(seconds: f32) -> Result<f32, String> {
    if seconds.is_finite() && seconds > 0.0 && seconds <= MOST_DAY_SECONDS {
        Ok(seconds)
    } else {
        Err(format!("a day is above 0 and at most {MOST_DAY_SECONDS} seconds, not {seconds}"))
    }
}

/// Where the pane stands in the zone ([`WeatherView::stand`]), as the zone has it.
#[derive(Clone, Debug, PartialEq)]
pub enum Stand {
    /// Outside every region.
    Nowhere,
    /// At the middle of a weather region.
    Region { name: String, at: Vec3 },
    /// At the middle of an atmosphere volume, with its look's file.
    Volume { name: String, at: Vec3, look: PathBuf },
}

impl Stand {
    /// Resolves a name from a legacy script only when it picks a single kind.
    pub fn of(zone: &ZoneDocument, path: &Path, name: Option<&str>) -> Result<Self, String> {
        Self::resolve(zone, path, name, None)
    }

    pub(crate) fn resolve(
        zone: &ZoneDocument,
        path: &Path,
        name: Option<&str>,
        kind: Option<StandKind>,
    ) -> Result<Self, String> {
        let Some(name) = name else { return Ok(Self::Nowhere) };
        let region = zone
            .weather_plan
            .iter()
            .flat_map(|plan| &plan.regions)
            .find(|region| kind != Some(StandKind::Volume) && region.name == name);
        let volume =
            zone.volumes.iter().find(|volume| kind != Some(StandKind::Region) && volume.name == name);
        match (region, volume) {
            (Some(_), Some(_)) => Err(format!(
                "Both a weather region and an atmosphere volume are called {name:?}. Use WeatherStandAt(kind: Region, name: {name:?}) or WeatherStandAt(kind: Volume, name: {name:?})."
            )),
            (Some(region), None) => {
                Ok(Self::Region { name: name.to_owned(), at: Vec3::from(region.position) })
            }
            (None, Some(volume)) => Ok(Self::Volume {
                name: name.to_owned(),
                at: Vec3::from(volume.position),
                look: beside(path, &volume.look),
            }),
            (None, None) => Err(format!("the zone has no matching weather stand called {name:?}")),
        }
    }

    /// Where it stands, if anywhere.
    #[must_use]
    pub fn at(&self) -> Option<Vec3> {
        match self {
            Self::Nowhere => None,
            Self::Region { at, .. } | Self::Volume { at, .. } => Some(*at),
        }
    }
}

/// A path a document at `document` names, from its folder, with `.` and `..` taken out as written (no file is
/// read): how a zone names its weather library and its volumes' looks, and what an open document's path is held to.
#[must_use]
pub fn beside(document: &Path, named: &str) -> PathBuf {
    normal(&document.parent().unwrap_or(Path::new("")).join(named))
}

/// `path` with `.` and `..` taken out as written.
#[must_use]
pub fn normal(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir if matches!(out.components().next_back(), Some(Component::Normal(_))) => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// The zone's plan over `states` (the library as edited, its text), cooked as the cook does it
/// ([`sapphire_zone::weather::cook`]: regions by their names' IDs, which break a tie of priorities) and read as the
/// world reads a cooked one ([`WeatherSetup::read`]): every state it names held to the library. `None` for a zone
/// with no plan.
pub fn setup(zone: &ZoneDocument, states: &str) -> Result<Option<WeatherSetup>, String> {
    let Some(plan) = &zone.weather_plan else { return Ok(None) };
    let cooked = sapphire_zone::weather::cook(plan, states.to_owned());
    WeatherSetup::read(&cooked).map(Some).map_err(|error| error.to_string())
}

/// One band of the day's strip: a slot's hours on the plan's day 0, the state its seed picks that day, and the change
/// into it from the state before, with the hours of it left from the band's start on the pane's day.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Band {
    pub from: f32,
    pub to: f32,
    /// The hours from the band's start to its slot's end: for the day's last slot, on past midnight to the next day's
    /// first; for the band before the first slot, to that slot.
    pub lasts: f32,
    pub state: usize,
    pub change: Option<(usize, f32)>,
}

impl Band {
    /// Whether its change takes longer than the slot lasts, which the scrub shows as if it finished
    /// ([`sapphire_world::weather::WeatherPlan::played`] doesn't model a third state).
    #[must_use]
    pub fn outlasted(&self) -> bool {
        self.change.is_some_and(|(_, hours)| hours > self.lasts)
    }
}

/// The plan's day 0 as the strip draws it, on a day of `day_seconds`: from midnight, the slot running past it from
/// the day before, with what is left of its change if that runs past midnight too, then each slot by its index (never
/// an hour fed back through [`WeatherSchedule::slot_at`], which can land a hundredth short).
#[must_use]
pub fn strip(states: &WeatherDocument, schedule: &WeatherSchedule, day_seconds: f32) -> Vec<Band> {
    let starts: Vec<(usize, f32)> = schedule.starts().collect();
    let (Some(&(_, first)), Some(&(last, last_from))) = (starts.first(), starts.last()) else {
        return Vec::new();
    };
    let hour_seconds = day_seconds / DAY_HOURS;
    // The last slot lasts to the next day's first.
    let wrapped = DAY_HOURS - last_from + first;
    let mut bands = Vec::with_capacity(starts.len() + 1);
    let mut before = schedule.pick(-1, last);
    if first > 0.0 {
        // The day before's last change began at its slot's start, so it shows here only for its hours past midnight.
        let prior = match starts.len() {
            1 => schedule.pick(-2, last),
            count => schedule.pick(-1, starts[count - 2].0),
        };
        let change = (prior != before)
            .then(|| (prior, states.seconds(prior, before) / hour_seconds - (DAY_HOURS - last_from)))
            .filter(|&(_, left)| left > 0.0);
        bands.push(Band { from: 0.0, to: first, lasts: first, state: before, change });
    }
    for (place, &(slot, from)) in starts.iter().enumerate() {
        let state = schedule.pick(0, slot);
        let (to, lasts) =
            starts.get(place + 1).map_or((DAY_HOURS, wrapped), |&(_, next)| (next, next - from));
        let change = (before != state).then(|| (before, states.seconds(before, state) / hour_seconds));
        bands.push(Band { from, to, lasts, state, change });
        before = state;
    }
    bands
}

/// What the stage shows at the scrub, and what the pane reads out of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Scrubbed {
    pub states: Arc<WeatherDocument>,
    pub blend: WeatherBlend,
    pub shares: Weather,
    /// The volume's look laid over the town, where the pane stands in a volume.
    pub over: Option<(PathBuf, TodTimeline)>,
}

impl Scrubbed {
    /// The states and shares of `plan` over `states` at `view`'s scrub, standing at `stand` (whose regions show only
    /// where it stands in one), with `over`, the volume's look, laid over the town if it stands in one.
    #[must_use]
    pub fn at(
        states: Arc<WeatherDocument>,
        plan: &WeatherPlan,
        view: &WeatherView,
        stand: &Stand,
        over: Option<(PathBuf, TodTimeline)>,
    ) -> Self {
        let clock =
            WeatherClock { seconds: 0.0, day: 0, hours: view.hour, day_length: Some(view.day_seconds) };
        let outside = WeatherPlan::new(plan.schedule().clone(), Vec::new());
        let (plan, probe) = match stand.at() {
            Some(at) => (plan, at),
            None => (&outside, Vec3::ZERO),
        };
        let blend = plan.played(&states, clock, probe);
        let shares = rewarm(&states, plan, clock, probe);
        Self { states, blend, shares, over }
    }

    /// The look-dev town's look at the scrub: its own day and rigs, the volume's look over them if the pane stands in
    /// one, and the scrub's weather.
    #[must_use]
    pub fn town_look(&self) -> TownLook {
        TownLook {
            over: self.over.as_ref().map(|(_, look)| look.clone()),
            weather: Some(TownWeather {
                states: Arc::clone(&self.states),
                blend: self.blend,
                shares: self.shares,
            }),
            ..TownLook::default()
        }
    }

    /// The blend as `--weather-state` spells it: `<state>` or `<from>:<to>@<weight>`.
    #[must_use]
    pub fn weather_state(&self) -> String {
        let name = |state: usize| self.states.states().get(state).map_or("", |state| state.name.as_str());
        match self.blend.from {
            Some(from) if from != self.blend.to && self.blend.weight() < 1.0 => {
                format!("{}:{}@{:?}", name(from), name(self.blend.to), self.blend.weight())
            }
            Some(from) if self.blend.weight() <= 0.0 => name(from).to_owned(),
            _ => name(self.blend.to).to_owned(),
        }
    }

    /// The sandbox's flags for a capture of the same at `view`: what a person runs to check the pane against
    /// `sapphire_sandbox --capture`. `None` unless the library is the presets the sandbox was built with
    /// ([`default_weather`]): `--weather-state` names those states, so an edited state or a zone's own library
    /// would draw something else. The `--day` it names is read from its file, which the pane checks is saved. The
    /// shares it lays (`--weather`, all five) carry the weather's cover too (M6 V5): snow and sand by their shares,
    /// frost by the state's and the ice share, as the pane draws them.
    #[must_use]
    pub fn sandbox_args(&self, view: &WeatherView) -> Option<Vec<String>> {
        let shipped = default_weather();
        if !Arc::ptr_eq(&self.states, &shipped) && *self.states != *shipped {
            return None;
        }
        let Weather { wetness, puddles, snow, sand, ice } = self.shares;
        let mut args = vec![
            "--look-dev".to_owned(),
            view.shot.name().to_lowercase(),
            "--tier".to_owned(),
            view.tier.key().to_owned(),
            "--time-of-day".to_owned(),
            format!("{:?}", view.hour),
            "--weather-state".to_owned(),
            self.weather_state(),
            "--weather".to_owned(),
            format!("{wetness:?},{puddles:?},{snow:?},{sand:?},{ice:?}"),
        ];
        if let Some((path, _)) = &self.over {
            args.extend(["--day".to_owned(), path.display().to_string()]);
        }
        Some(args)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRESETS: &str = include_str!("../../../content/weather/presets.weather.ron");

    fn zone(plan: &str) -> ZoneDocument {
        let text = format!(
            r#"(type: "sapphire::zone::ZoneDocument", version: 2, data: (grid: (cell_size: 16.0), weather_plan: Some({plan}),
                volumes: [(id: "cave", name: "cave", position: (0.0, 1.0, 40.0), shape: Sphere(radius: 4.0), look: "../looks/cave_day.ron", blend: 1.0)]))"#
        );
        ZoneDocument::from_ron(&text).expect("a zone")
    }

    const PLAN: &str = r#"(states: "presets.weather.ron", seed: 4,
        schedule: [(from: 0.0, states: [(state: "clear")]), (from: 12.0, states: [(state: "rain")])],
        regions: [(name: "peak", position: (0.0, 0.0, 20.0), shape: Sphere(radius: 5.0), state: "snow")])"#;

    /// A path a zone names is from its folder, `..` and `.` taken out as written.
    #[test]
    fn a_named_path_is_from_the_documents_folder() {
        assert_eq!(
            beside(Path::new("/c/zones/a.zone.ron"), "../weather/./b.weather.ron"),
            PathBuf::from("/c/weather/b.weather.ron")
        );
        assert_eq!(normal(Path::new("a/../../b")), PathBuf::from("../b"));
    }

    /// The scrub reads the plan: a slot's state, the change into the next at its start in world seconds, a region's
    /// state where it stands in one, and the shares re-warmed on arriving: rain's puddles after an hour of it.
    #[test]
    fn a_scrub_reads_the_plan_at_its_hour_and_stand() {
        let zone = zone(PLAN);
        let setup = setup(&zone, PRESETS).expect("reads").expect("a plan");
        let states = Arc::clone(&setup.document);
        let state = |name: &str| states.state(name).expect("shipped");
        let path = Path::new("/c/zones/z.zone.ron");
        let at = |hour: f32, stand: Option<&str>| {
            let view = WeatherView { hour, stand: stand.map(str::to_owned), ..WeatherView::default() };
            let stand = Stand::of(&zone, path, view.stand.as_deref()).expect("stands");
            Scrubbed::at(Arc::clone(&states), &setup.plan, &view, &stand, None)
        };
        let morning = at(9.0, None);
        assert_eq!(morning.blend, WeatherBlend::settled(state("clear")));
        assert_eq!(morning.shares.wetness, 0.0, "dry all morning");
        // 15 s of world time into the 30 s change: a minute an hour.
        let changing = at(12.25, None);
        assert_eq!(
            changing.blend,
            WeatherBlend { from: Some(state("clear")), to: state("rain"), weight: 0.5 }
        );
        assert_eq!(changing.weather_state(), "clear:rain@0.5");
        let wet = at(13.0, None);
        assert!(wet.shares.wetness > 0.5 && wet.shares.puddles > 0.0, "{:?}", wet.shares);
        assert_eq!(
            at(12.25, Some("peak")).blend,
            WeatherBlend::settled(state("snow")),
            "the region's, settled"
        );
        let Stand::Volume { look, .. } = Stand::of(&zone, path, Some("cave")).expect("stands") else {
            panic!("a volume")
        };
        assert_eq!(look, PathBuf::from("/c/looks/cave_day.ron"));
        assert!(Stand::of(&zone, path, Some("nowhere")).is_err());
        let args =
            wet.sandbox_args(&WeatherView { hour: 13.0, ..WeatherView::default() }).expect("the presets");
        assert_eq!(
            args[..8],
            [
                "--look-dev",
                "hero",
                "--tier",
                "desktop-high",
                "--time-of-day",
                "13.0",
                "--weather-state",
                "rain"
            ]
        );
        // The peak's snow lays its cover (M6 V5): the pane's shares hold it, and its flags lay them, so the
        // sandbox's capture draws the snow on the town's surfaces the pane draws.
        let peak = at(13.0, Some("peak"));
        assert!(peak.shares.is_covered(), "{:?}", peak.shares);
        let args =
            peak.sandbox_args(&WeatherView { hour: 13.0, ..WeatherView::default() }).expect("the presets");
        let shares = &args[args.iter().position(|arg| arg == "--weather").expect("the shares") + 1];
        let snow: f32 = shares.split(',').nth(2).expect("five shares").parse().expect("a share");
        assert_eq!(snow, peak.shares.snow);
    }

    /// A plan naming a state its library hasn't doesn't read, by its field.
    #[test]
    fn a_plan_naming_a_state_the_library_lacks_says_which() {
        let zone = zone(&PLAN.replace("\"snow\"", "\"hurricane\""));
        let why = setup(&zone, PRESETS).expect_err("refused");
        assert!(why.contains("weather_plan.regions[0].state") && why.contains("hurricane"), "{why}");
    }

    #[test]
    fn a_day_is_a_length_of_world_time() {
        assert_eq!(day_seconds(60.0), Ok(60.0));
        for wrong in [0.0, -1.0, f32::NAN, f32::INFINITY, MOST_DAY_SECONDS * 2.0] {
            assert!(day_seconds(wrong).is_err(), "{wrong}");
        }
    }

    /// The strip walks the slots by index: a slot at an hour whose f32 reads back a hundredth short (18.3, 9.9, 4.2)
    /// is one band from its hour to the next slot's, and the slot after it shows, each with the change into it.
    #[test]
    fn the_strip_shows_every_slot_once_whatever_its_hour() {
        let states = default_weather();
        let state = |name: &str| states.state(name).expect("shipped");
        let (clear, rain, storm, mist) = (state("clear"), state("rain"), state("storm"), state("mist"));
        let schedule = |slots: Vec<(f32, usize)>| {
            let slots = slots.into_iter().map(|(from, state)| (from, vec![(state, 1)])).collect();
            WeatherSchedule::new(7, slots, states.states().len()).expect("a schedule")
        };
        let day = schedule(vec![(6.0, clear), (15.0, rain), (18.3, storm), (21.0, mist)]);
        let bands = strip(&states, &day, DAY_SECONDS);
        let spans: Vec<_> = bands.iter().map(|band| (band.from, band.to, band.state)).collect();
        assert_eq!(
            spans,
            [
                (0.0, 6.0, mist),
                (6.0, 15.0, clear),
                (15.0, 18.3, rain),
                (18.3, 21.0, storm),
                (21.0, 24.0, mist)
            ]
        );
        // The storm's change in from the rain, 30 s on a day of a minute an hour.
        assert_eq!(bands[3].change, Some((rain, 0.5)));
        assert_eq!(
            bands[0].change, None,
            "the day before's change into the slot running past midnight is over by it"
        );
        let early = schedule(vec![(4.2, rain), (9.9, clear)]);
        let spans: Vec<_> =
            strip(&states, &early, DAY_SECONDS).iter().map(|band| (band.from, band.to)).collect();
        assert_eq!(spans, [(0.0, 4.2), (4.2, 9.9), (9.9, 24.0)]);
        // On a day of 24 s a 30 s change outlasts an hour's slot.
        let short = strip(&states, &day, 24.0);
        assert!(short.iter().any(Band::outlasted) && !bands.iter().any(Band::outlasted));
        // The last slot, the mist from 21:00, lasts to the next day's 6:00: on a day whose hour is a fifth of its
        // change, the change takes five hours, longer than to midnight and shorter than the slot.
        let into_mist = states.seconds(storm, mist);
        assert!(into_mist > 0.0);
        let slow = strip(&states, &day, into_mist / 5.0 * DAY_HOURS);
        let last = *slow.last().expect("a band");
        assert_eq!((last.from, last.to, last.lasts), (21.0, 24.0, 9.0));
        assert!(!last.outlasted(), "{last:?}");
        // The day before's change into its mist runs on to 2:00, so the band from midnight shows its last two hours.
        let (from, left) = slow[0].change.expect("the day before's change, still running");
        assert!(from == storm && (left - 2.0).abs() < 1e-3, "{:?}", slow[0]);
        assert_eq!((slow[0].to, slow[0].lasts), (6.0, 6.0));
        assert!(!slow[0].outlasted());
        // A slot at midnight has no band before it, and its change comes in from the day before's last slot; one at
        // 23.99 is a band of its own to midnight, and its change outlasts it.
        let edges = schedule(vec![(0.0, clear), (23.99, rain)]);
        let bands = strip(&states, &edges, DAY_SECONDS);
        let spans: Vec<_> = bands.iter().map(|band| (band.from, band.to, band.state)).collect();
        assert_eq!(spans, [(0.0, 23.99, clear), (23.99, 24.0, rain)]);
        let hour = DAY_SECONDS / DAY_HOURS;
        assert_eq!(
            bands[0].change,
            Some((rain, states.seconds(rain, clear) / hour)),
            "in from the day before"
        );
        assert_eq!(bands[1].change, Some((clear, states.seconds(clear, rain) / hour)));
        assert!(!bands[0].outlasted() && bands[1].outlasted());
        // One slot is the whole day, its state running past midnight from the day before, with no change.
        let one = strip(&states, &schedule(vec![(12.0, storm)]), DAY_SECONDS);
        let spans: Vec<_> =
            one.iter().map(|band| (band.from, band.to, band.lasts, band.state, band.change)).collect();
        assert_eq!(spans, [(0.0, 12.0, 12.0, storm, None), (12.0, 24.0, 24.0, storm, None)]);
    }

    /// Two regions of equal priority overlapping: the pane shows the one the game does, the lower of their names' IDs,
    /// whichever the document writes first.
    #[test]
    fn overlapping_regions_show_the_games_pick() {
        let id = |name: &str| sapphire_core::Name::new(name).as_u64();
        let (low, high) = if id("hollow") < id("ridge") { ("hollow", "ridge") } else { ("ridge", "hollow") };
        let plan = format!(
            r#"(states: "presets.weather.ron", seed: 4, schedule: [(from: 0.0, states: [(state: "clear")])],
                regions: [(name: "{high}", position: (0.0, 0.0, 20.0), shape: Sphere(radius: 5.0), state: "rain"),
                          (name: "{low}", position: (1.0, 0.0, 20.0), shape: Sphere(radius: 5.0), state: "snow")])"#
        );
        let zone = zone(&plan);
        let setup = setup(&zone, PRESETS).expect("reads").expect("a plan");
        let path = Path::new("/c/zones/z.zone.ron");
        let view = WeatherView { stand: Some(high.to_owned()), ..WeatherView::default() };
        let stand = Stand::of(&zone, path, view.stand.as_deref()).expect("stands");
        let scrubbed = Scrubbed::at(Arc::clone(&setup.document), &setup.plan, &view, &stand, None);
        let snow = setup.document.state("snow").expect("shipped");
        assert_eq!(scrubbed.blend, WeatherBlend::settled(snow), "{low}'s, standing in {high}'s middle");
    }

    /// The sandbox's flags name the shipped states, so a library that differs from them prints none.
    #[test]
    fn an_edited_library_prints_no_sandbox_command() {
        let zone = zone(PLAN);
        let edited = PRESETS.replacen("stars: 0.2,", "stars: 0.3,", 1);
        assert_ne!(edited, PRESETS);
        let setup = setup(&zone, &edited).expect("reads").expect("a plan");
        let scrubbed = Scrubbed::at(
            Arc::clone(&setup.document),
            &setup.plan,
            &WeatherView::default(),
            &Stand::Nowhere,
            None,
        );
        assert_eq!(scrubbed.sandbox_args(&WeatherView::default()), None);
    }
}
