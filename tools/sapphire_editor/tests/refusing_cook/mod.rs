//! A stand-in for the pipeline's cook of a zone's navigation (M6 T11), for the kittest and its script twin, which
//! run where there's no pipeline: it reads the zone as saved and refuses every spawner, checkpoint and spline point
//! past [`EDGE`] along X as the cook refuses one off the navmesh, each on its field and at its place, the first
//! leading and the rest beside it. `tests/cook.rs` holds the same through the real cook.
#![allow(dead_code, reason = "each test binary uses its own part")]

use std::fs;
use std::path::{Path, PathBuf};

use sapphire_editor::cook::{CookRefusal, Cooked, Refused, Runner, Running};
use sapphire_zone::ZoneDocument;

/// Where the stand-in's navmesh ends, along X, in metres.
pub const EDGE: f32 = 10.0;

/// A zone with a navmesh (over colliders no document here holds: the stand-in reads none), of two spawners (the
/// first walking a patrol), a checkpoint and the patrol, every one on the stand-in's.
pub const ZONE: &str = r#"(type: "sapphire::zone::ZoneDocument", version: 2, data: (
    grid: (cell_size: 16.0),
    colliders: Some("3b0f5c1e-8d2a-4e7b-9c6f-1a2b3c4d5e6f"),
    navigation: Some((min: (-16.0, -16.0), max: (32.0, 16.0))),
    spawners: [
        (name: "west", position: (0.0, 0.0, 0.0), spawns: "warrior", patrol: "walk"),
        (name: "lost", position: (0.0, 0.0, 4.0), spawns: "warrior"),
    ],
    checkpoints: [(name: "gate", position: (0.0, 0.0, -4.0), yaw_degrees: 0.0, volume: Sphere(radius: 1.0))],
    splines: [(name: "walk", points: [(0.0, 0.0, 0.0), (4.0, 0.0, 4.0)])],
))"#;

/// The cook: it lands when nothing is past the edge, and refuses everything that is otherwise.
#[derive(Debug)]
pub struct RefusingCook {
    pub zone: PathBuf,
}

impl Runner for RefusingCook {
    fn reads(&self, _: &Path) -> bool {
        true
    }

    fn start(&mut self, _: bool) -> Result<Option<Box<dyn Running>>, CookRefusal> {
        Ok(Some(Box::new(Refusing(self.zone.clone()))))
    }
}

#[derive(Debug)]
struct Refusing(PathBuf);

impl Running for Refusing {
    fn finish(&mut self, _: bool) -> Option<Result<Cooked, CookRefusal>> {
        Some(refusal_of(&self.0))
    }
}

fn refusal_of(zone: &Path) -> Result<Cooked, CookRefusal> {
    let text = fs::read_to_string(zone).expect("saved");
    let document = ZoneDocument::from_ron(&text).expect("the zone reads");
    let mut refused = Vec::new();
    let mut refuse = |field: String, place: [f32; 3]| {
        if place[0] > EDGE {
            let message = format!("failed to cook zone\n`{field}` at {place:?} isn't on the navmesh");
            refused.push(Refused {
                source: Some(zone.to_owned()),
                field: Some(field),
                message,
                place: Some(place),
            });
        }
    };
    for (index, spawner) in document.spawners.iter().enumerate() {
        refuse(format!("spawners[{index}]"), spawner.position);
    }
    for (index, checkpoint) in document.checkpoints.iter().enumerate() {
        refuse(format!("checkpoints[{index}]"), checkpoint.position);
    }
    for (index, spline) in document.splines.iter().enumerate() {
        for (point, place) in spline.points.iter().enumerate() {
            refuse(format!("splines[{index}].points[{point}]"), *place);
        }
    }
    if refused.is_empty() {
        return Ok(Cooked::default());
    }
    let first = refused.remove(0);
    Err(CookRefusal {
        source: first.source,
        field: first.field,
        message: first.message,
        place: first.place,
        further: refused,
    })
}

/// The ID [`ZONE`] names its colliders by, which no file here holds unless a test writes [`COLLIDERS`] there.
pub const COLLIDERS_ID: &str = "3b0f5c1e-8d2a-4e7b-9c6f-1a2b3c4d5e6f";

/// Colliders for [`ZONE`], a floor under its points.
pub const COLLIDERS: &str = r#"(type: "sapphire::colliders::ColliderDocument", version: 1, data: (colliders: [
    (name: "west", shape: Box(half_extents: (10.0, 0.5, 10.0)), position: (0.0, -0.5, 0.0)),
]))"#;

/// [`COLLIDERS`]' sidecar, with [`COLLIDERS_ID`].
#[must_use]
pub fn colliders_meta() -> String {
    format!(
        r#"(type: "sapphire::assets::AssetMeta", version: 1, data: (id: "{COLLIDERS_ID}", importer: Colliders(())))"#
    )
}

/// The commands that drag the second spawner, the checkpoint and the patrol's second point past the edge, or back.
#[must_use]
pub fn drags(off: bool) -> String {
    let x = if off { 20.0 } else { 0.0 };
    let point = if off { 20.0 } else { 4.0 };
    format!(
        r#"SetProperty(path: "spawners[\"lost\"].position[0]", value: "{x:.1}"), SetProperty(path: "checkpoints[\"gate\"].position[0]", value: "{x:.1}"), SetProperty(path: "splines[\"walk\"].points[1][0]", value: "{point:.1}")"#
    )
}

/// The fields the stand-in refuses once [`drags`] has taken them off.
pub const REFUSED: [&str; 3] = ["spawners[1]", "checkpoints[0]", "splines[0].points[1]"];

/// What the viewport labels each of [`REFUSED`] with, at its mark.
pub const LABELS: [&str; 3] = [
    "spawners[1]: isn't on the navmesh",
    "checkpoints[0]: isn't on the navmesh",
    "splines[0].points[1]: isn't on the navmesh",
];
