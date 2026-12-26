//! A zone's weather plan (M6 W8a): which of a weather document's states its sky shows, and where, as
//! presentation alone.
//!
//! - **`states`**: a `WeatherDocument`, from this document's directory, as `day` is: the cook checks it,
//!   holds its text in the zone and holds every state the plan names to it. The shipped presets are
//!   `content/weather/presets.weather.ron`.
//! - **`schedule`**: the day in slots, each from its hour to the next slot's (the last wrapping past
//!   midnight to the first's), each a weighted choice of states. Which a slot shows on a day is a hash
//!   of `seed`, the day and the slot, so it's the same every time the clock reads that day and hour,
//!   and nothing is saved. One slot of one state is that weather all day.
//! - **`regions`**: places with weather of their own, each a [`ZoneShape`] about its position naming a
//!   state, which shows while the camera is inside it, over the schedule. Where regions overlap, the
//!   highest `priority` wins, and of equals the first by ID.
//! - **`overrides`** (M6 Y6): story beats, each a story flag naming a state, which shows over the schedule
//!   and the regions while a script, a dialogue or a save has the flag set (anything but 0), arriving in its
//!   `seconds` of world time or the document's for the pair, and goes, by the document's, once the flag
//!   clears. The first listed whose flag is set wins, so list a later beat above an earlier one. The stage
//!   asks the story's flags every frame, so a beat holds across a load with the flag the save kept.
//!
//! ```ron
//! weather_plan: Some((
//!     states: "../../weather/presets.weather.ron",
//!     seed: 7,
//!     schedule: [
//!         (from: 6.0, states: [(state: "clear", weight: 3), (state: "overcast")]),
//!         (from: 15.0, states: [(state: "rain"), (state: "overcast")]),
//!         (from: 21.0, states: [(state: "mist")]),
//!     ],
//!     regions: [(name: "summit", position: (0.0, 80.0, -120.0), shape: Ellipsoid(radii: (60.0, 30.0, 40.0), yaw: 20.0), state: "snow")],
//!     overrides: [(flag: "bridge_burned", state: "storm", seconds: Some(45.0))],
//! )),
//! ```
//!
//! **A plan alone** (M6 Y9): the same plan may be a document of its own (`*.weather_plan.ron`,
//! [`ZoneWeatherPlan::from_ron`]), its `states` from its own directory, which a tool lays over a zone's: the
//! sandbox's `--weather-plan`, as the exit run's day lies over the nature zone's own plan.
//!
//! **Presentation only:** the plan cooks into [`ZonePresentation::weather_plan`](crate::ZonePresentation),
//! which no digest reads, so no replay moves. A zone's fixed `weather` (its wet shares, M5 L4) is still
//! read as it was.

use bevy_reflect::Reflect;
use sapphire_core::Name;
use sapphire_reflect::Versioned;
use serde::{Deserialize, Serialize};

use crate::cooked::{ArchivedZonePresentation, check_ids};
use crate::document::{ZoneError, check_distinct, check_name, check_names, check_path, check_position};
use crate::shape::ZoneShape;

/// The most slots a zone's day may hold.
pub const MAX_SLOTS: usize = 48;
/// The most choices a slot may hold.
pub const MAX_CHOICES: usize = 64;
/// The most weather regions a zone may hold.
pub const MAX_REGIONS: usize = 64;
/// The most story flags' overrides a zone's plan may hold (M6 Y6).
pub const MAX_OVERRIDES: usize = 32;

/// A zone's weather plan, as its document writes it (see the [module docs](self)). It is written two ways, in a
/// zone document and as a document of its own (M6 Y9, [`Self::from_ron`]), so a field changed here bumps both
/// [`ZoneWeatherPlan`]'s version and the zone's (`Zone::VERSION`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct ZoneWeatherPlan {
    /// A `WeatherDocument`, from this document's directory.
    pub states: String,
    #[serde(default)]
    pub seed: u32,
    pub schedule: Vec<WeatherSlot>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub regions: Vec<WeatherRegion>,
    /// Story beats' weather (M6 Y6), the first listed whose flag is set winning.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub overrides: Vec<WeatherOverride>,
}

/// One slot of a zone's day: from its hour to the next slot's, a weighted choice of states. The same
/// plain value in the document and in the cooked zone.
#[derive(
    Clone,
    Debug,
    PartialEq,
    Serialize,
    Deserialize,
    Reflect,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
#[rkyv(derive(Debug))]
pub struct WeatherSlot {
    /// Its first hour, `0 ≤ from < 24`, after the slot before it.
    pub from: f32,
    pub states: Vec<WeatherChoice>,
}

/// A state a slot may show, and how often against the slot's others.
#[derive(
    Clone,
    Debug,
    PartialEq,
    Serialize,
    Deserialize,
    Reflect,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
#[rkyv(derive(Debug))]
pub struct WeatherChoice {
    /// One of the weather document's states, by name.
    pub state: String,
    /// Above 0; 1 by default.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub weight: u32,
}

fn one() -> u32 {
    1
}

#[allow(clippy::trivially_copy_pass_by_ref, reason = "serde's `skip_serializing_if` passes a reference")]
fn is_one(value: &u32) -> bool {
    *value == 1
}

/// A place with weather of its own (see the [module docs](self)).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct WeatherRegion {
    /// Unique among the zone's regions: its identity.
    pub name: String,
    /// The shape's centre, in metres.
    pub position: [f32; 3],
    pub shape: ZoneShape,
    /// One of the weather document's states, by name.
    pub state: String,
    /// Which wins where regions overlap: the highest. A region written without one, as the editor's weather pane
    /// adds one (M6 Y8), reflects as 0 too.
    #[serde(default, skip_serializing_if = "is_zero")]
    #[reflect(default)]
    pub priority: u8,
}

#[allow(clippy::trivially_copy_pass_by_ref, reason = "serde's `skip_serializing_if` passes a reference")]
fn is_zero(value: &u8) -> bool {
    *value == 0
}

/// A story beat's weather (M6 Y6, see the [module docs](self)): `state` over the schedule and the regions while
/// the story flag `flag` is set. The same plain value in the document and in the cooked zone.
#[derive(
    Clone,
    Debug,
    PartialEq,
    Serialize,
    Deserialize,
    Reflect,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
#[rkyv(derive(Debug))]
pub struct WeatherOverride {
    /// A story flag, by its name (`content/flags.ron`): one override a flag.
    pub flag: String,
    /// One of the weather document's states, by name.
    pub state: String,
    /// The seconds of world time it takes to arrive, 0 or more; the document's for the pair without. Its going
    /// takes the document's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<f32>,
}

/// A zone's weather plan, cooked: the states' document as its text, the cook having checked it and held
/// every name here to it.
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedWeatherPlan {
    /// The `WeatherDocument`, as RON text.
    pub states: String,
    pub seed: u32,
    pub schedule: Vec<WeatherSlot>,
    /// By ascending ID.
    pub regions: Vec<CookedWeatherRegion>,
    /// As the document lists them (M6 Y6): the first whose flag is set wins.
    pub overrides: Vec<WeatherOverride>,
}

/// A weather region, cooked: see [`WeatherRegion`].
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedWeatherRegion {
    /// The name's hash ([`Name`]).
    pub id: u64,
    pub name: String,
    pub position: [f32; 3],
    pub shape: ZoneShape,
    pub state: String,
    pub priority: u8,
}

impl ArchivedCookedWeatherRegion {
    pub fn position(&self) -> [f32; 3] {
        self.position.each_ref().map(|value| value.to_native())
    }
}

impl ArchivedCookedWeatherPlan {
    /// The plan as plain values: what a reader takes off the frame's thread to parse its states.
    #[must_use]
    pub fn to_native(&self) -> CookedWeatherPlan {
        CookedWeatherPlan {
            states: self.states.as_str().to_owned(),
            seed: self.seed.to_native(),
            schedule: self.schedule.iter().map(ArchivedWeatherSlot::to_native).collect(),
            regions: self
                .regions
                .iter()
                .map(|region| CookedWeatherRegion {
                    id: region.id.to_native(),
                    name: region.name.as_str().to_owned(),
                    position: region.position(),
                    shape: region.shape.to_native(),
                    state: region.state.as_str().to_owned(),
                    priority: region.priority,
                })
                .collect(),
            overrides: self.overrides.iter().map(ArchivedWeatherOverride::to_native).collect(),
        }
    }
}

impl ArchivedWeatherOverride {
    #[must_use]
    pub fn to_native(&self) -> WeatherOverride {
        WeatherOverride {
            flag: self.flag.as_str().to_owned(),
            state: self.state.as_str().to_owned(),
            seconds: self.seconds.as_ref().map(|seconds| seconds.to_native()),
        }
    }
}

impl ArchivedWeatherSlot {
    #[must_use]
    pub fn to_native(&self) -> WeatherSlot {
        WeatherSlot {
            from: self.from.to_native(),
            states: self
                .states
                .iter()
                .map(|choice| WeatherChoice {
                    state: choice.state.as_str().to_owned(),
                    weight: choice.weight.to_native(),
                })
                .collect(),
        }
    }
}

impl Versioned for ZoneWeatherPlan {
    /// 1: M6 Y9, a plan as a document of its own. A zone's plan is its zone's, by the zone's version.
    const VERSION: u32 = 1;
}

impl ZoneWeatherPlan {
    /// Reads a plan written as a document of its own (M6 Y9) and checks it as a zone's cook would, naming the
    /// field of what's wrong; whether its states are its document's is the reader's to check, which reads them.
    pub fn from_ron(text: &str) -> Result<Self, ZoneError> {
        let plan: Self = sapphire_serialize::from_ron(text).map_err(Box::new)?;
        check(&plan)?;
        Ok(plan)
    }

    /// Every state the plan names, the schedule's, the regions' then the overrides', each once in the order
    /// first named: what a cook holds to the states' document.
    pub fn names(&self) -> Vec<&str> {
        let mut names: Vec<&str> = Vec::new();
        let scheduled =
            self.schedule.iter().flat_map(|slot| slot.states.iter().map(|choice| choice.state.as_str()));
        let regions = self.regions.iter().map(|region| region.state.as_str());
        for name in scheduled.chain(regions).chain(self.overrides.iter().map(|beat| beat.state.as_str())) {
            if !names.contains(&name) {
                names.push(name);
            }
        }
        names
    }
}

/// Whether a document's plan is one a cook can take, naming the field of what isn't. Whether its states
/// are the document's is the cook's to check, which reads the document.
pub(crate) fn check(plan: &ZoneWeatherPlan) -> Result<(), ZoneError> {
    let invalid =
        |name: String| move |problem: String| ZoneError::invalid(format!("weather_plan.{name}"), problem);
    check_path(&plan.states).map_err(invalid("states".to_owned()))?;
    check_schedule(&plan.schedule).map_err(|(field, problem)| invalid(field)(problem))?;
    if plan.regions.len() > MAX_REGIONS {
        let problem =
            format!("{} regions is more than the {MAX_REGIONS} a zone may hold", plan.regions.len());
        return Err(ZoneError::invalid("weather_plan.regions", problem));
    }
    check_names("weather_plan.regions", plan.regions.iter().map(|region| region.name.as_str()))?;
    for (index, region) in plan.regions.iter().enumerate() {
        let field = |name: &str| format!("regions[{index}].{name}");
        check_position(region.position).map_err(invalid(field("position")))?;
        region.shape.check().map_err(invalid(field("shape")))?;
        check_name(&region.state).map_err(invalid(field("state")))?;
    }
    check_overrides(&plan.overrides).map_err(|(field, problem)| invalid(field)(problem))
}

/// Whether a plan's overrides are ones a stage can follow (M6 Y6): at most [`MAX_OVERRIDES`], each flag named
/// once, each naming a state, each one's seconds finite and 0 or more. Returns the field and what's wrong.
fn check_overrides(overrides: &[WeatherOverride]) -> Result<(), (String, String)> {
    if overrides.len() > MAX_OVERRIDES {
        let problem =
            format!("{} overrides is more than the {MAX_OVERRIDES} a plan may hold", overrides.len());
        return Err(("overrides".to_owned(), problem));
    }
    for (index, beat) in overrides.iter().enumerate() {
        let field = |name: &str| format!("overrides[{index}].{name}");
        check_name(&beat.flag).map_err(|problem| (field("flag"), problem))?;
        if overrides[..index].iter().any(|earlier| earlier.flag == beat.flag) {
            return Err((field("flag"), format!("`{}` has an override already", beat.flag)));
        }
        check_name(&beat.state).map_err(|problem| (field("state"), problem))?;
        if beat.seconds.is_some_and(|seconds| !(seconds.is_finite() && seconds >= 0.0)) {
            return Err((field("seconds"), "must be 0 or more".to_owned()));
        }
    }
    Ok(())
}

/// Whether a schedule's slots make a day: 1 to [`MAX_SLOTS`], their hours within it and rising, each
/// slot 1 to [`MAX_CHOICES`] states, each named and weighing something. Returns the field and what's
/// wrong.
fn check_schedule(schedule: &[WeatherSlot]) -> Result<(), (String, String)> {
    if schedule.is_empty() || schedule.len() > MAX_SLOTS {
        return Err(("schedule".to_owned(), format!("{} slots isn't from 1 to {MAX_SLOTS}", schedule.len())));
    }
    let mut previous: Option<f32> = None;
    for (index, slot) in schedule.iter().enumerate() {
        let field = |name: &str| format!("schedule[{index}].{name}");
        if !(slot.from.is_finite() && (0.0..24.0).contains(&slot.from)) {
            return Err((field("from"), format!("{} isn't 0 ≤ hours < 24", slot.from)));
        }
        // Slots start on hundredths of an hour (`WeatherSchedule`), so two closer than that are one.
        let tick = |from: f32| (from * 100.0).round().min(2399.0);
        if previous.is_some_and(|previous| tick(slot.from) <= tick(previous)) {
            return Err((
                field("from"),
                "hours must rise by a hundredth or more from slot to slot".to_owned(),
            ));
        }
        previous = Some(slot.from);
        if slot.states.is_empty() || slot.states.len() > MAX_CHOICES {
            return Err((
                field("states"),
                format!("{} states isn't from 1 to {MAX_CHOICES}", slot.states.len()),
            ));
        }
        for (choice_index, choice) in slot.states.iter().enumerate() {
            let choice_field = |name: &str| format!("schedule[{index}].states[{choice_index}].{name}");
            check_name(&choice.state).map_err(|problem| (choice_field("state"), problem))?;
            if choice.weight == 0 {
                return Err((choice_field("weight"), "it weighs nothing".to_owned()));
            }
        }
    }
    Ok(())
}

/// A checked document's plan, cooked with its states' document's `text`: each region's ID its name's, in ID order,
/// which breaks a tie of priorities. The editor's weather pane (M6 Y8) reads a plan by this too, so it picks the
/// game's region where two overlap.
pub fn cook(plan: &ZoneWeatherPlan, text: String) -> Result<CookedWeatherPlan, ZoneError> {
    if text.is_empty() {
        return Err(ZoneError::invalid("weather_plan.states", "the states document is empty"));
    }
    let mut regions: Vec<CookedWeatherRegion> = plan
        .regions
        .iter()
        .map(|region| CookedWeatherRegion {
            id: Name::new(&region.name).as_u64(),
            name: region.name.clone(),
            position: region.position,
            shape: region.shape,
            state: region.state.clone(),
            priority: region.priority,
        })
        .collect();
    regions.sort_unstable_by_key(|region| region.id);
    check_distinct("weather_plan.regions", &regions, |region| (region.id, &region.name))?;
    Ok(CookedWeatherPlan {
        states: text,
        seed: plan.seed,
        schedule: plan.schedule.clone(),
        regions,
        overrides: plan.overrides.clone(),
    })
}

/// Whether a cooked zone's plan is one a cook would write, whatever wrote it.
pub(crate) fn validate(presentation: &ArchivedZonePresentation) -> Result<(), ZoneError> {
    let Some(plan) = presentation.weather_plan.as_ref() else { return Ok(()) };
    let invalid =
        |field: String| move |problem: String| ZoneError::invalid(format!("weather_plan.{field}"), problem);
    if plan.states.is_empty() {
        return Err(ZoneError::invalid("weather_plan.states", "the document's text is empty"));
    }
    let schedule: Vec<WeatherSlot> = plan.schedule.iter().map(ArchivedWeatherSlot::to_native).collect();
    check_schedule(&schedule).map_err(|(field, problem)| invalid(field)(problem))?;
    let regions = &plan.regions;
    if regions.len() > MAX_REGIONS {
        let problem = format!("{} regions is more than the {MAX_REGIONS} a zone may hold", regions.len());
        return Err(ZoneError::invalid("weather_plan.regions", problem));
    }
    check_ids(
        "weather_plan.regions",
        regions.iter().map(|region| (region.id.to_native(), region.name.as_str())),
    )?;
    for region in regions.iter() {
        let field = format!("regions `{}`", region.name.as_str());
        check_position(region.position()).map_err(invalid(field.clone()))?;
        region.shape.to_native().check().map_err(invalid(field.clone()))?;
        check_name(region.state.as_str()).map_err(invalid(field))?;
    }
    let overrides: Vec<WeatherOverride> =
        plan.overrides.iter().map(ArchivedWeatherOverride::to_native).collect();
    check_overrides(&overrides).map_err(|(field, problem)| invalid(field)(problem))
}

#[cfg(test)]
mod tests {
    use crate::{ZoneDocument, ZoneError};

    fn document(plan: &str) -> Result<ZoneDocument, ZoneError> {
        ZoneDocument::from_ron(&format!(
            r#"(type: "sapphire::zone::ZoneDocument", version: 1, data: (grid: (cell_size: 32.0), weather_plan: Some(({plan}))))"#
        ))
    }

    const STATES: &str = r#"states: "../weather/presets.weather.ron""#;

    fn plan(more: &str) -> String {
        format!(
            r#"{STATES}, schedule: [(from: 6.0, states: [(state: "clear", weight: 3), (state: "rain")]), (from: 20.0, states: [(state: "mist")])]{more}"#
        )
    }

    /// The plan with `overrides` (M6 Y6).
    fn beats(overrides: &str) -> String {
        plan(&format!(", overrides: [{overrides}]"))
    }

    fn summit(more: &str) -> String {
        plan(&format!(
            r#", regions: [(name: "summit", position: (0.0, 80.0, 0.0), shape: Sphere(radius: 40.0), state: "snow"{more})]"#
        ))
    }

    /// A plan written as a document of its own (M6 Y9) reads as a zone's would; a field out of range is refused by
    /// its path under `weather_plan`, and a version the reader doesn't know is refused.
    #[test]
    fn a_plan_alone_reads_and_refuses_as_a_zones_does() {
        use sapphire_reflect::Versioned as _;

        use crate::weather::ZoneWeatherPlan;
        let alone = |version: u32, plan: &str| {
            ZoneWeatherPlan::from_ron(&format!(
                r#"(type: "sapphire::zone::ZoneWeatherPlan", version: {version}, data: ({plan}))"#
            ))
        };
        let read = alone(ZoneWeatherPlan::VERSION, &plan("")).expect("a good plan");
        assert_eq!(read.names(), ["clear", "rain", "mist"]);
        let late = plan("").replace("from: 20.0", "from: 25.0");
        match alone(1, &late) {
            Err(ZoneError::Invalid { field, .. }) => assert_eq!(field, "weather_plan.schedule[1].from"),
            other => panic!("an hour past the day: {other:?}"),
        }
        assert!(alone(2, &plan("")).is_err(), "a version it doesn't know");
    }

    /// A plan's shares lie over the zone's fixed weather (M6 Y2): the cook warns of a zone that sets both.
    #[test]
    fn a_fixed_weather_beside_a_plan_is_warned_of() {
        let planned = document(&plan("")).expect("a good document");
        assert!(planned.warnings().is_empty(), "a plan alone");
        let both = ZoneDocument::from_ron(&format!(
            r#"(type: "sapphire::zone::ZoneDocument", version: 1, data: (grid: (cell_size: 32.0), weather: Some((wetness: 0.5, puddles: 0.2)), weather_plan: Some(({}))))"#,
            plan("")
        ))
        .expect("a good document");
        let warnings = both.warnings();
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].starts_with("weather:") && warnings[0].contains("shadowed"), "{warnings:?}");
        let fixed = ZoneDocument { weather_plan: None, ..both };
        assert!(fixed.warnings().is_empty(), "fixed weather alone");
    }

    #[test]
    fn the_last_hundredth_accepts_one_slot_and_the_states_text_must_exist() {
        let late = plan("").replace("from: 20.0", "from: 23.999");
        let zone = document(&late).unwrap();
        let plan = zone.weather_plan.unwrap();
        assert!(super::cook(&plan, String::new()).is_err());
        let error = document(&late.replace("from: 6.0", "from: 23.99")).unwrap_err().to_string();
        assert!(error.contains("schedule[1].from"), "{error}");
    }

    #[test]
    fn a_plan_takes_its_defaults_and_names_its_states_once() {
        let document = document(&summit("")).expect("a good document");
        let plan = document.weather_plan.as_ref().expect("there");
        assert_eq!(plan.seed, 0);
        assert_eq!(plan.schedule[1].states[0].weight, 1, "a choice weighs 1 by default");
        assert_eq!(plan.regions[0].priority, 0);
        assert_eq!(plan.names(), ["clear", "rain", "mist", "snow"]);
        assert!(plan.overrides.is_empty(), "no story beats by default");
        let text = sapphire_serialize::to_ron(&document).expect("writes");
        assert!(
            !text.contains("weight: 1") && text.contains("weight: 3") && !text.contains("priority"),
            "{text}"
        );
        assert_eq!(ZoneDocument::from_ron(&text).expect("reads back"), document);
    }

    /// A plan's story beats (M6 Y6) read in their order, name their states after the regions', and write their
    /// seconds only when they give some.
    #[test]
    fn a_plans_overrides_keep_their_order_and_name_their_states() {
        let beats = r#", overrides: [(flag: "bridge_burned", state: "storm", seconds: Some(45.0)), (flag: "thaw", state: "rain")]"#;
        let document = document(&format!("{}{beats}", summit(""))).expect("a good document");
        let plan = document.weather_plan.as_ref().expect("there");
        let flags: Vec<&str> = plan.overrides.iter().map(|beat| beat.flag.as_str()).collect();
        assert_eq!(flags, ["bridge_burned", "thaw"]);
        assert_eq!((plan.overrides[0].seconds, plan.overrides[1].seconds), (Some(45.0), None));
        assert_eq!(plan.names(), ["clear", "rain", "mist", "snow", "storm"]);
        let text = sapphire_serialize::to_ron(&document).expect("writes");
        assert_eq!(text.matches("seconds").count(), 1, "{text}");
        assert_eq!(ZoneDocument::from_ron(&text).expect("reads back"), document);
    }

    #[test]
    fn a_bad_plan_is_refused_by_its_field() {
        let cases = [
            (format!("{STATES}, schedule: []"), "weather_plan.schedule"),
            (plan("").replace("from: 6.0", "from: 24.0"), "weather_plan.schedule[0].from"),
            (plan("").replace("from: 20.0", "from: 6.0"), "weather_plan.schedule[1].from"),
            (plan("").replace("[(state: \"mist\")]", "[]"), "weather_plan.schedule[1].states"),
            (plan("").replace("weight: 3", "weight: 0"), "weather_plan.schedule[0].states[0].weight"),
            (plan("").replace("\"rain\"", "\"\""), "weather_plan.schedule[0].states[1].state"),
            (plan("").replace("../weather", "/weather"), "weather_plan.states"),
            (summit("").replace("radius: 40.0", "radius: 0.0"), "weather_plan.regions[0].shape"),
            (summit("").replace("(0.0, 80.0, 0.0)", "(1e9, 80.0, 0.0)"), "weather_plan.regions[0].position"),
            (summit("").replace("\"snow\"", "\"\""), "weather_plan.regions[0].state"),
            (summit("").replace(r#"regions: ["#, r#"regions: [(name: "summit", position: (0.0, 0.0, 0.0), shape: Sphere(radius: 1.0), state: "snow"), "#), "weather_plan.regions[1].name"),
            (beats(r#"(flag: "", state: "storm")"#), "weather_plan.overrides[0].flag"),
            (beats(r#"(flag: "a", state: "storm"), (flag: "a", state: "rain")"#), "weather_plan.overrides[1].flag"),
            (beats(r#"(flag: "a", state: "")"#), "weather_plan.overrides[0].state"),
            (beats(r#"(flag: "a", state: "storm", seconds: Some(-1.0))"#), "weather_plan.overrides[0].seconds"),
            (beats(r#"(flag: "a", state: "storm", seconds: Some(inf))"#), "weather_plan.overrides[0].seconds"),
            (beats(&(0..33).map(|flag| format!(r#"(flag: "f{flag}", state: "storm")"#)).collect::<Vec<_>>().join(", ")), "weather_plan.overrides"),
        ];
        for (plan, field) in cases {
            let message = document(&plan).expect_err(field).to_string();
            assert!(message.contains(field), "`{message}` must name `{field}`");
        }
        let message = document(&plan(", rain: 1.0")).expect_err("unknown").to_string();
        assert!(message.contains("rain"), "{message}");
    }
}
