//! The water pane's model (M6 H7): what the pane reads of a zone's water and shows over the viewport, apart from
//! egui and the editor's state, so it's tested on its own. The pane is `app/water.rs`.
//!
//! - **The cooked river** ([`RiverMarks`]): each river's reading as the editor's last cook made it (M6 H3a,
//!   `sapphire_zone::water::river`), by the cooked zone's water, drawn as debug draw's marks over the zone's view:
//!   each stretch along its points, with an arrow down its way as long as its current is fast, in the falls' colour
//!   where it's part of one; each fall's drop from its lip to its foot and a line across each, as wide as the water
//!   there; and each spray or mist site as a ring as wide as it's strong. The pane lists the same, with each
//!   stretch's way and slope, each fall's lip, foot and widths and each site's kind and strength. Read once a cook,
//!   as the navmesh's outline is ([`crate::overlay::NavOutline::read`]).
//! - **The water's debug views** ([`VIEWS`]): off and the renderer's three water views (M6 H7,
//!   `sapphire_render::debug_view::DebugView::WATER`), set through the `r.debug_view` cvar the viewport's stage reads
//!   each frame, as `--debug-view` sets it on a capture: what the viewport shows is the capture's.
//! - **A wave's heading** ([`heading`], [`direction`]): the document holds a wave's way as an `(x, z)` vector of
//!   any length; the pane shows and sets it as degrees from +x toward +z, the vector's length kept.
//! - **A body's own probe** ([`probe_literal`]): the reflection probe the cook would place over it
//!   (`WaterBody::placed_probe`), at a point the pane is given, as an entry of the zone's `reflections` the body then
//!   names, so its handle moves it.

use std::sync::Arc;

use sapphire_assets::AssetId;
use sapphire_core::debug_draw::{self as dd, Color, Shape, Style};
use sapphire_math::Vec3;
use sapphire_render::DebugView;
use sapphire_zone::water::river::{CookedFall, CookedRiver, CookedStretch, WaterSite, WaterSiteKind};
use sapphire_zone::{WaterBody, WaterShape, Zone};

use crate::cooked::Cook;

/// A still stretch's colour.
pub const STRETCH: Color = Color::rgb(80, 220, 255);
/// A fall's colour: its stretches, its drop and its lip and foot.
pub const FALL: Color = Color::rgb(255, 150, 40);
/// A rapids site's ring.
pub const RAPIDS: Color = Color::rgb(240, 250, 255);
/// A fall's foot's ring.
pub const FALL_FOOT: Color = Color::rgb(255, 90, 200);

/// How long a stretch's arrow is for each metre a second of its current, and its least and most, in metres.
const ARROW_PER_SPEED: f32 = 0.5;
const ARROW_LEAST: f32 = 0.4;
const ARROW_MOST: f32 = 3.0;
/// A site's ring's radius at no strength, and what full strength adds, in metres.
const SITE_RING: f32 = 0.5;
const SITE_STRENGTH: f32 = 1.5;

/// What the pane shows in the viewport, by name: off and the water views.
pub const VIEWS: [DebugView; 4] =
    [DebugView::Off, DebugView::WaterDepth, DebugView::WaterShore, DebugView::WaterFlow];

/// The view `name` names, of [`VIEWS`]: refused for any other, saying which there are.
pub fn view_named(name: &str) -> Result<DebugView, String> {
    DebugView::from_name(name).filter(|view| VIEWS.contains(view)).ok_or_else(|| {
        let names: Vec<&str> = VIEWS.iter().map(|view| view.name()).collect();
        format!("no water view `{name}`: {}", names.join(", "))
    })
}

/// One river's cooked reading, with its points' places.
#[derive(Clone, Debug, PartialEq)]
pub struct RiverMark {
    /// The body's name.
    pub body: String,
    /// Its points' surfaces' middles: stretch `i` runs from point `i` to point `i + 1`.
    pub points: Vec<Vec3>,
    pub stretches: Vec<CookedStretch>,
    pub falls: Vec<CookedFall>,
    pub sites: Vec<WaterSite>,
}

impl RiverMark {
    /// `river`'s marks, along `points`.
    #[must_use]
    pub fn of(body: &str, points: Vec<Vec3>, river: &CookedRiver) -> Self {
        Self {
            body: body.to_owned(),
            points,
            stretches: river.stretches.clone(),
            falls: river.falls.clone(),
            sites: river.sites.clone(),
        }
    }

    /// What marks it, each shape with its colour (see the [module docs](self)).
    #[must_use]
    pub fn shapes(&self) -> Vec<(Shape, Color)> {
        let mut shapes =
            Vec::with_capacity(self.stretches.len() * 2 + self.falls.len() * 3 + self.sites.len());
        for (index, stretch) in self.stretches.iter().enumerate() {
            let (Some(&from), Some(&to)) = (self.points.get(index), self.points.get(index + 1)) else {
                continue;
            };
            let color = if stretch.fall { FALL } else { STRETCH };
            shapes.push((Shape::Line { from, to }, color));
            let middle = (from + to) * 0.5;
            let speed = (stretch.speed[0] + stretch.speed[1]) * 0.5;
            let length = (speed * ARROW_PER_SPEED).clamp(ARROW_LEAST, ARROW_MOST);
            let way = Vec3::new(stretch.way[0], 0.0, stretch.way[1]);
            shapes.push((Shape::Arrow { from: middle, to: middle + way * length }, color));
        }
        for fall in &self.falls {
            let (lip, foot) = (Vec3::from(fall.lip), Vec3::from(fall.foot));
            shapes.push((Shape::Arrow { from: lip, to: foot }, FALL));
            let way = |stretch: u16| {
                let way = self.stretches.get(usize::from(stretch)).map_or([1.0, 0.0], |stretch| stretch.way);
                Vec3::new(-way[1], 0.0, way[0])
            };
            for (at, across, width) in
                [(lip, way(fall.stretches[0]), fall.width[0]), (foot, way(fall.stretches[1]), fall.width[1])]
            {
                let half = across * (width * 0.5);
                shapes.push((Shape::Line { from: at - half, to: at + half }, FALL));
            }
        }
        for site in &self.sites {
            let color = match site.kind {
                WaterSiteKind::Rapids => RAPIDS,
                WaterSiteKind::FallFoot => FALL_FOOT,
            };
            let radius = SITE_RING + SITE_STRENGTH * site.strength;
            shapes
                .push((Shape::Circle { center: Vec3::from(site.position), normal: Vec3::Y, radius }, color));
        }
        shapes
    }
}

/// Every river's cooked reading in a zone, in its water's order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RiverMarks {
    pub rivers: Vec<RiverMark>,
}

impl RiverMarks {
    /// The readings of the zone `zone` in `cook`: `Err` if the cook hasn't the zone or it doesn't read. A river
    /// cooked with no reading (before H3a's version) has none.
    pub fn read(cook: &Cook, zone: AssetId) -> Result<Self, String> {
        let bytes = cook.read_zone(zone)?.ok_or("the cook has no such zone: a save of it cooks one")?;
        let cooked = Zone::read(&bytes).map_err(|error| format!("the cooked zone doesn't read: {error}"))?;
        let mut rivers = Vec::new();
        for (volume, surface) in cooked.simulation.water.iter().zip(cooked.presentation.water.iter()) {
            let Some(river) = surface.river.as_ref() else { continue };
            let volume = volume.to_native();
            let WaterShape::River { points } = &volume.shape else { continue };
            let points = points.iter().map(|point| Vec3::from(point.at)).collect();
            rivers.push(RiverMark::of(&volume.name, points, &river.to_native()));
        }
        Ok(Self { rivers })
    }

    /// Every river's shapes, in order.
    #[must_use]
    pub fn shapes(&self) -> Vec<(Shape, Color)> {
        self.rivers.iter().flat_map(RiverMark::shapes).collect()
    }

    /// Draws them in debug draw, while `fits` says a shape's call fits, and says how many it drew.
    pub fn draw(&self, mut fits: impl FnMut(usize) -> bool) -> usize {
        if !dd::enabled() {
            return 0;
        }
        let mut drawn = 0;
        for (shape, color) in self.shapes() {
            if !fits(1) {
                break;
            }
            dd::shape(shape, Style::new(color).on_top());
            drawn += 1;
        }
        drawn
    }
}

/// A read of a zone's rivers from a cook, as the pane keeps it: the zone, the cook's generation and what it read.
#[derive(Clone, Debug)]
pub struct RiversRead {
    pub zone: AssetId,
    pub generation: u64,
    pub marks: Result<Arc<RiverMarks>, String>,
}

/// A wave's heading in degrees from +x toward +z, in `[0, 360)`.
#[must_use]
pub fn heading(direction: [f32; 2]) -> f32 {
    direction[1].atan2(direction[0]).to_degrees().rem_euclid(360.0)
}

/// The way `degrees` from +x toward +z heads, as long as `like` (or 1 where it has no length).
#[must_use]
pub fn direction(degrees: f32, like: [f32; 2]) -> [f32; 2] {
    let length = like[0].hypot(like[1]);
    let length = if length > 0.0 && length.is_finite() { length } else { 1.0 };
    match degrees.rem_euclid(360.0) {
        0.0 => [length, 0.0],
        90.0 => [0.0, length],
        180.0 => [-length, 0.0],
        270.0 => [0.0, -length],
        degrees => {
            let (sin, cos) = degrees.to_radians().sin_cos();
            [cos * length, sin * length]
        }
    }
}

/// The name of a body's own probe: `<body> probe`. The automatic one takes the body's own name.
#[must_use]
pub fn probe_name(body: &str) -> String {
    format!("{body} probe")
}

/// The probe `body` would have placed over it (`WaterBody::placed_probe`), standing at `at`, as a literal of the
/// zone's `reflections`, its parallax box moved with it, named for the body ([`probe_name`]): refused for a body that names a probe
/// already, and for the sea, which reflects the sky.
pub fn probe_literal(body: &WaterBody, at: [f32; 3]) -> Result<String, String> {
    let probe = probe_at(body, at)?;
    let triple = |[x, y, z]: [f32; 3]| format!("({x:?}, {y:?}, {z:?})");
    Ok(format!(
        "(name: {}, position: {}, parallax: (min: {}, max: {}))",
        ron::to_string(&probe.name).map_err(|error| error.to_string())?,
        triple(probe.position),
        triple(probe.parallax.min),
        triple(probe.parallax.max)
    ))
}

pub(crate) fn probe_at(body: &WaterBody, at: [f32; 3]) -> Result<sapphire_zone::ReflectionProbe, String> {
    if let Some(named) = &body.probe {
        return Err(format!("`{}` reflects the probe `{named}` already: move that one", body.name));
    }
    let placed =
        body.placed_probe().ok_or_else(|| format!("`{}` is the sea, which reflects the sky", body.name))?;
    if !at.iter().all(|value| value.is_finite()) {
        return Err("a probe's place is three numbers".to_owned());
    }
    let shift = Vec3::from(at) - Vec3::from(placed.position);
    Ok(sapphire_zone::ReflectionProbe {
        name: probe_name(&body.name),
        position: at,
        parallax: sapphire_zone::ParallaxBox {
            min: (Vec3::from(placed.parallax.min) + shift).to_array(),
            max: (Vec3::from(placed.parallax.max) + shift).to_array(),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn river() -> CookedRiver {
        let stretch = |fall, speed| CookedStretch {
            way: [1.0, 0.0],
            speed: [speed; 2],
            slope: 0.1,
            along: [0.0, 4.0],
            fall,
        };
        CookedRiver {
            stretches: vec![stretch(false, 2.0), stretch(true, 4.0), stretch(false, 20.0)],
            falls: vec![CookedFall {
                stretches: [1, 1],
                lip: [4.0, 2.0, 0.0],
                foot: [8.0, 0.0, 0.0],
                along: [4.0, 8.0],
                width: [3.0, 5.0],
            }],
            sites: vec![
                WaterSite { kind: WaterSiteKind::Rapids, position: [2.0, 2.0, 0.0], strength: 0.5 },
                WaterSite { kind: WaterSiteKind::FallFoot, position: [8.0, 0.0, 0.0], strength: 1.0 },
            ],
        }
    }

    #[test]
    fn a_rivers_marks_follow_its_reading() {
        let points = vec![
            Vec3::new(0.0, 2.0, 0.0),
            Vec3::new(4.0, 2.0, 0.0),
            Vec3::new(8.0, 0.0, 0.0),
            Vec3::new(12.0, 0.0, 0.0),
        ];
        let mark = RiverMark::of("brook", points, &river());
        let shapes = mark.shapes();
        // Two a stretch, three a fall, one a site.
        assert_eq!(shapes.len(), 3 * 2 + 3 + 2);
        assert_eq!(
            shapes[0],
            (Shape::Line { from: Vec3::new(0.0, 2.0, 0.0), to: Vec3::new(4.0, 2.0, 0.0) }, STRETCH)
        );
        // Its arrow down its way, a metre at 2 m/s; the fall's stretch in its colour; the fastest held to the most.
        assert_eq!(
            shapes[1],
            (Shape::Arrow { from: Vec3::new(2.0, 2.0, 0.0), to: Vec3::new(3.0, 2.0, 0.0) }, STRETCH)
        );
        assert_eq!(shapes[2].1, FALL);
        let Shape::Arrow { from, to } = shapes[5].0 else { panic!("an arrow") };
        assert_eq!(from.distance(to), ARROW_MOST);
        // The drop, then its lip and foot across the way, as wide as the water.
        assert_eq!(
            shapes[6],
            (Shape::Arrow { from: Vec3::new(4.0, 2.0, 0.0), to: Vec3::new(8.0, 0.0, 0.0) }, FALL)
        );
        let Shape::Line { from, to } = shapes[7].0 else { panic!("a line") };
        assert_eq!((from.distance(to), (from + to) * 0.5), (3.0, Vec3::new(4.0, 2.0, 0.0)));
        let Shape::Line { from, to } = shapes[8].0 else { panic!("a line") };
        assert_eq!(from.distance(to), 5.0);
        assert_eq!(
            shapes[9],
            (Shape::Circle { center: Vec3::new(2.0, 2.0, 0.0), normal: Vec3::Y, radius: 1.25 }, RAPIDS)
        );
        assert_eq!(shapes[10].1, FALL_FOOT);
        let marks = RiverMarks { rivers: vec![mark.clone(), mark] };
        assert_eq!(marks.shapes().len(), 2 * shapes.len());
    }

    #[test]
    fn the_views_are_off_and_the_waters_by_name() {
        for view in VIEWS {
            assert_eq!(view_named(view.name()), Ok(view));
        }
        let refused = view_named("wireframe").unwrap_err();
        assert!(refused.contains("water-depth") && refused.contains("off"), "{refused}");
    }

    #[test]
    fn a_heading_turns_a_way_and_keeps_its_length() {
        assert_eq!(heading([1.0, 0.0]), 0.0);
        assert_eq!(heading([0.0, 2.0]), 90.0);
        assert_eq!(heading([0.0, -1.0]), 270.0);
        assert_eq!(direction(90.0, [2.0, 0.0]), [0.0, 2.0]);
        assert_eq!(direction(180.0, [0.0, 0.0]), [-1.0, 0.0]);
        assert_eq!(direction(360.0, [2.0, 0.0]), [2.0, 0.0]);
        let short = direction(45.0, [0.0003, 0.0]);
        assert!((short[0].hypot(short[1]) - 0.0003).abs() < 1e-9);
        assert!((heading(short) - 45.0).abs() < 0.001);
        for degrees in [0.0, 33.0, 145.5, 300.0] {
            assert!((heading(direction(degrees, [0.6, 0.8])) - degrees).abs() < 0.1, "{degrees}");
        }
    }

    #[test]
    fn a_bodys_own_probe_stands_where_its_put_with_its_box() {
        let body: WaterBody = ron::from_str(
            "(name: \"pond\", shape: Lake(outline: [(0.0, 0.0), (4.0, 0.0), (4.0, 4.0), (0.0, 4.0)], height: 1.0))",
        )
        .expect("a body");
        let placed = body.placed_probe().expect("a lake's");
        let at = [placed.position[0] + 1.0, placed.position[1], placed.position[2]];
        let literal = probe_literal(&body, at).expect("placed");
        let probe: sapphire_zone::ReflectionProbe = ron::from_str(&literal).expect("a probe");
        assert_eq!((probe.name.as_str(), probe.position), ("pond probe", at));
        assert_eq!(probe.parallax.min[0], placed.parallax.min[0] + 1.0);
        let named = WaterBody { probe: Some("other".to_owned()), ..body };
        assert!(probe_literal(&named, at).unwrap_err().contains("already"));
    }
}
