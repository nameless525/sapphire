//! The water pane's tests' content and cook (M6 H7), for its script twins (`scripts.rs`): a zone with a pond and a
//! brook that falls partway, a water material of the pond's with a wave, each with its sidecar, and a cook of the
//! zone as saved. The cook is this test's own pack, written as the cooker writes one, by ID, and replaced whole
//! through a rename: the zone as `sapphire_zone` cooks it, each river given a reading made here from its points as
//! H3a's are (a stretch a pair of points, a fall each run of steep ones, a mist site at each fall's foot and a spray
//! site on the fastest still stretch), which the cooked zone's reader checks (`ArchivedCookedRiver::validate`). The
//! pipeline's own reading of a river is its tests'.
#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};

use sapphire_assets::pack::{Codec, PackAsset, write_pack};
use sapphire_assets::{AssetId, AssetKind};
use sapphire_editor::cook::{CookRefusal, CookResult, Cooked, Runner, Running};
use sapphire_editor::{Editor, Options};
use sapphire_zone::water::river::FALL_SLOPE;
use sapphire_zone::water::{CookedFall, CookedRiver, CookedStretch};
use sapphire_zone::{RiverPoint, WaterShape, WaterSite, WaterSiteKind, ZoneDocument, ZoneGeometry};

pub const DRY: &str = r#"(type:"sapphire::zone::ZoneDocument",version:3,data:(
        grid:(cell_size:32.0),
        instances:[(id:"boat",mesh:"467e16dd-dcf3-4c8a-aefc-8c61d80386b0",at:(0.0,1.0,0.0))],
    ))"#;

pub const ZONE_ID: &str = "5a7e0000-0000-4000-8000-0000000000a1";
pub const MATERIAL_ID: &str = "5a7e0000-0000-4000-8000-0000000000b2";

/// The zone: a pond with its material, and a brook that runs level, falls 6 m over 4 m and runs on.
pub const ZONE: &str = r#"(
    type: "sapphire::zone::ZoneDocument",
    version: 3,
    data: (
        grid: (cell_size: 32.0),
        spawners: [(name: "start", position: (1.0, 0.0, 1.0), spawns: "player")],
        reflections: [(name: "bank", position: (0.0, 8.0, 0.0), parallax: (min: (-8.0, -1.0, -8.0), max: (8.0, 12.0, 8.0)))],
        water: [
            (
                name: "pond",
                shape: Lake(outline: [(10.0, 10.0), (18.0, 10.0), (18.0, 18.0), (10.0, 18.0)], height: 0.0),
                material: Some("5a7e0000-0000-4000-8000-0000000000b2"),
            ),
            (
                name: "brook",
                shape: River(points: [
                    (at: (-20.0, 6.0, 0.0), width: 4.0, speed: 1.5),
                    (at: (-4.0, 6.0, 0.0), width: 4.0, speed: 2.5),
                    (at: (0.0, 0.0, 0.0), width: 5.0, speed: 3.0),
                    (at: (16.0, 0.0, 0.0), width: 6.0, speed: 1.0),
                ]),
            ),
        ],
    ),
)
"#;

/// The pond's material: one Gerstner wave and one detail normal.
pub const MATERIAL: &str = r#"(
    type: "sapphire::render::WaterMaterial",
    version: 3,
    data: (
        waves: (
            gerstner: [(direction: (1.0, 0.0), wavelength: 8.0, amplitude: 0.1, steepness: 0.5)],
            details: [(direction: (0.0, 1.0), wavelength: 1.5, amplitude: 0.02)],
        ),
    ),
)
"#;

/// The zone and its material in a content folder, and an empty cook folder beside it.
#[derive(Clone, Debug)]
pub struct Shore {
    pub root: PathBuf,
    pub cook: PathBuf,
    pub zone: PathBuf,
    pub material: PathBuf,
}

impl Shore {
    /// The content under `dir`'s `content/w/`, with sidecars, and an empty cook folder beside it.
    #[must_use]
    pub fn new(dir: &Path) -> Self {
        let root = dir.join("content");
        let zone = root.join("w").join("shore.zone.ron");
        let material = root.join("w").join("pond.material.ron");
        fs::create_dir_all(zone.parent().expect("a folder")).expect("its folder");
        for (path, text, id) in [(&zone, ZONE, ZONE_ID), (&material, MATERIAL, MATERIAL_ID)] {
            fs::write(path, text).expect("the document");
            let sidecar = sapphire_document::identity::sidecar_text(AssetId::from_text(id), None);
            fs::write(sapphire_document::identity::sidecar_path(path), sidecar).expect("its sidecar");
        }
        let cook = dir.join("cook");
        fs::create_dir_all(&cook).expect("the cook's folder");
        Self { root, cook, zone, material }
    }

    /// Cooks the zone as it is on disk, its rivers read: the pack replaced whole, as a cook replaces it.
    pub fn cook(&self) -> CookedRiver {
        let text = fs::read_to_string(&self.zone).expect("the zone");
        let document = ZoneDocument::from_ron(&text).expect("it reads");
        let id = AssetId::from_text(ZONE_ID);
        let mut brook = None;
        let mut rivers = std::collections::BTreeMap::new();
        for body in &document.water {
            if let WaterShape::River { points } = &body.shape {
                let river = reading(points);
                brook = Some(river.clone());
                rivers.insert(body.name.clone(), river);
            }
        }
        // Its probes' bakes stand in by an ID: nothing here reads their cubes.
        let geometry = ZoneGeometry {
            reflections: Some(id.sub_asset("reflections")),
            rivers,
            ..ZoneGeometry::default()
        };
        let zone = document.cook(geometry).expect("it cooks");
        let bytes = zone.to_cooked().expect("cooked");
        let asset =
            PackAsset::encode(id, AssetKind::Zone, Codec::None, &bytes, Vec::new(), 1).expect("encoded");
        let pack = write_pack(vec![asset]).expect("a pack");
        let staged = self.cook.join("shore.spack.new");
        fs::write(&staged, pack).expect("written");
        fs::rename(staged, self.cook.join("shore.spack")).expect("in place");
        brook.expect("the brook")
    }
}

/// A river's reading from its points, as H3a's cook makes one (see the module's docs).
#[must_use]
pub fn reading(points: &[RiverPoint]) -> CookedRiver {
    let mut stretches = Vec::new();
    let mut along = 0.0f32;
    for pair in points.windows(2) {
        let (a, b) = (pair[0].at, pair[1].at);
        let (dx, dz) = (b[0] - a[0], b[2] - a[2]);
        let length = (dx * dx + dz * dz).sqrt();
        let slope = (a[1] - b[1]) / length;
        stretches.push(CookedStretch {
            way: [dx / length, dz / length],
            speed: [pair[0].speed, pair[1].speed],
            slope,
            along: [along, along + length],
            fall: f64::from(slope) > FALL_SLOPE,
        });
        along += length;
    }
    let mut falls = Vec::new();
    let mut sites = Vec::new();
    let mut index = 0;
    while index < stretches.len() {
        if !stretches[index].fall {
            index += 1;
            continue;
        }
        let first = index;
        while index + 1 < stretches.len() && stretches[index + 1].fall {
            index += 1;
        }
        let foot = points[index + 1].at;
        falls.push(CookedFall {
            stretches: [first as u16, index as u16],
            lip: points[first].at,
            foot,
            along: [stretches[first].along[0], stretches[index].along[1]],
            width: [points[first].width, points[index + 1].width],
        });
        sites.push(WaterSite { kind: WaterSiteKind::FallFoot, position: foot, strength: 1.0 });
        index += 1;
    }
    let fastest = (0..stretches.len())
        .filter(|&at| !stretches[at].fall)
        .max_by(|&a, &b| stretches[a].speed[1].total_cmp(&stretches[b].speed[1]));
    if let Some(at) = fastest {
        let (a, b) = (points[at].at, points[at + 1].at);
        let middle = [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5, (a[2] + b[2]) * 0.5];
        sites.push(WaterSite { kind: WaterSiteKind::Rapids, position: middle, strength: 0.5 });
    }
    CookedRiver { stretches, falls, sites }
}

/// The editor's cooker for these tests: each cook the editor asks for (a save's) is [`Shore::cook`] of the files
/// as saved, landed at once.
#[derive(Debug)]
pub struct StandIn(pub Shore);

impl Runner for StandIn {
    fn reads(&self, _: &Path) -> bool {
        true
    }

    fn start(&mut self, _: bool) -> Result<Option<Box<dyn Running>>, CookRefusal> {
        self.0.cook();
        Ok(Some(Box::new(Landed)))
    }
}

/// A stand-in's cook, landed.
#[derive(Debug)]
struct Landed;

impl Running for Landed {
    fn finish(&mut self, _: bool) -> Option<CookResult> {
        Some(Ok(Cooked { packs: vec!["shore".to_owned()], files: Vec::new() }))
    }
}

/// An editor on the zone, as `--run` starts one, its cook the shore's and its roots the shore's content.
#[must_use]
pub fn editor(shore: &Shore) -> Editor {
    let mut editor = Editor::new(Options {
        file: Some(shore.zone.clone()),
        content: Some(shore.cook.clone()),
        link: Some("127.0.0.1:9".parse().expect("an address")),
        pipeline: None,
        game: None,
    });
    editor.documents_mut().set_roots(vec![shore.root.clone()]);
    editor.documents_mut().rescan().expect("a look");
    editor.cook_with(Box::new(StandIn(shore.clone())));
    editor
}
