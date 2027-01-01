//! The generated figures' clips (M3 C2) against the moves drawn under them. A move's frame data is tuned in its
//! document and its clip is posed in `tools/motion/`, so these hold the two together where it shows: feet land
//! when a move's hits and cues say they do, a weapon is drawn where it hits, and nobody slides while their clip
//! stands.

#![allow(
    clippy::disallowed_methods,
    reason = "a test's own measurements are never cooked (the crate's clippy.toml)"
)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use glam::{Affine3A, Quat, Vec3};
use sapphire_assets::AssetId;
use sapphire_assets::graph::v2::LayerMotion;
use sapphire_assets::skeleton::{NO_PARENT, Skeleton};
use sapphire_core::Name;
use sapphire_moves::{EnemyDocument, MoveSet, MoveSetDocument, Shape};
use sapphire_pipeline::anim_graph;
use sapphire_pipeline::clip::SampledClip;
use sapphire_pipeline::clip::retarget::HumanMap;
use sapphire_pipeline::import::{gltf, vrm};
use sapphire_pipeline::keypose;
use sapphire_pipeline::meta::{self, sidecar_path};
use sapphire_time::{SimDuration, TICK_HZ};
use sapphire_timeline::TimelineDocument;

fn content() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content")
}

/// The terrace boss: its folder, and its model's name. Its stomp's clip finds it, as code names no zone's boss.
fn boss() -> (&'static str, &'static str) {
    let folders = std::fs::read_dir(content().join("combat")).expect("the fighters' folders");
    let mut stomps = folders
        .map(|folder| folder.expect("a folder").path())
        .filter(|folder| folder.join("stomp.keypose.ron").is_file());
    let folder = stomps.next().expect("a fighter that stomps");
    assert_eq!(stomps.next(), None, "one fighter stomps, so its clip says who it is");
    let name: &str = folder.file_name().and_then(|name| name.to_str()).expect("a name").to_owned().leak();
    (name, name)
}

struct Figure {
    folder: PathBuf,
    skeleton: Skeleton,
    map: HumanMap,
    set: MoveSet,
}

impl Figure {
    fn load((folder, name): (&str, &str)) -> Self {
        let folder = content().join("combat").join(folder);
        let model = folder.join(format!("{name}.glb"));
        let (skeleton, map) = if model.is_file() {
            let imported = gltf::import(&model).expect("the figure");
            let skeleton = Skeleton::new(&imported.skin.as_ref().expect("skinned").joints);
            let settings = meta::read(&sidecar_path(&model)).expect("its sidecar");
            let bones = &settings.importer.clips().expect("a model's settings").humanoid;
            let map = HumanMap::from_names(bones, &skeleton).expect("a humanoid");
            (skeleton, map)
        } else {
            let bytes = std::fs::read(folder.join(format!("{name}.vrm"))).expect("the character");
            let imported = vrm::import(&bytes, None).expect("the character");
            let skeleton = Skeleton::new(&imported.mesh.skin.as_ref().expect("skinned").joints);
            (skeleton, HumanMap::from_rig(&vrm::import_rig(&bytes, None).expect("its rig")))
        };
        let text = std::fs::read_to_string(folder.join(format!("{name}.moves.ron"))).expect("its moves");
        let set = MoveSetDocument::parse(&text).expect("they parse").compile().expect("they compile");
        Self { folder, skeleton, map, set }
    }

    /// The clip a move of this name plays.
    fn clip(&self, mv: &str) -> SampledClip {
        self.clip_at(mv, &self.folder.join(format!("{mv}.keypose.ron")))
    }

    fn clip_at(&self, mv: &str, path: &Path) -> SampledClip {
        let document = keypose::read(&std::fs::read(path).expect("the move's clip")).expect("it reads");
        keypose::sample(&document, mv, &self.skeleton, &self.map, &[]).expect("it samples")
    }

    /// Where the clip draws a point that rides a joint, in the fighter's own space.
    fn drawn(&self, clip: &SampledClip, tick: usize, joint: &str, point: Vec3) -> Vec3 {
        let skeleton = &self.skeleton;
        let mut at = point;
        let mut up = Some(skeleton.names.iter().position(|name| name == joint).expect("the rig's joint"));
        while let Some(joint) = up {
            let rest = &skeleton.rest[joint];
            let turned = clip.rotations.iter().find(|(driven, _)| usize::from(*driven) == joint);
            let moved = clip.translations.iter().find(|(driven, _)| usize::from(*driven) == joint);
            let local = Affine3A::from_scale_rotation_translation(
                Vec3::from(rest.scale),
                turned.map_or(Quat::from_array(rest.rotation), |(_, samples)| samples[tick]),
                moved.map_or(Vec3::from(rest.translation), |(_, samples)| samples[tick]),
            );
            at = local.transform_point3(at);
            let parent = skeleton.parents[joint];
            up = (parent != NO_PARENT).then_some(usize::from(parent));
        }
        at
    }
}

/// A root goes from zero to its first key in a straight line, so a move whose clip stands before it travels needs a
/// key where it leaves: without one the fighter slides over the ground all through its wind-up.
///
/// It sees a clip's first stand, and only where a move has a clip of its own name with a root in it. The warrior's
/// have none.
#[test]
fn a_fighter_stands_while_its_clip_stands() {
    let (mut slides, mut stood) = (Vec::new(), 0);
    for path in fighters_files(".moves.ron") {
        let (folder, name) = (path.parent().expect("a folder"), text_of(&path));
        let of = |mv: &str| folder.join(format!("{mv}.keypose.ron"));
        // The heroine's moves are cooked from her clips, roots and all.
        if ["glb", "vrm"].iter().all(|model| !folder.join(format!("{name}.{model}")).is_file()) {
            continue;
        }
        let figure = Figure::load((folder.file_name().and_then(|name| name.to_str()).expect("a name"), name));
        for mv in figure.set.moves().iter().filter(|mv| mv.tables.ticks() > 0 && of(mv.label()).is_file()) {
            let clip = figure.clip(mv.label());
            let Some(root) = &clip.root else { continue };
            let stands = root.translation.iter().take_while(|at| at.length() < 0.001).count();
            stood += usize::from(stands > 1);
            let furthest = (0..stands as u64)
                .map(|tick| mv.tables.root_at(SimDuration::from_ticks(tick)).offset().length())
                .fold(0.0, f32::max);
            if furthest > 0.01 {
                slides.push(format!("{name}'s {}: {furthest:.3} m in {stands} ticks", mv.label()));
            }
        }
    }
    assert!(stood > 3, "some clips stand before they travel, of these: {stood}");
    assert!(slides.is_empty(), "it slides under a clip that stands: {slides:#?}");
}

/// The boss's stomp shakes the ground round its foot, so its hit starts, and its dust and thud come, as the
/// foot lands.
#[test]
fn a_stomp_hits_as_the_foot_lands() {
    let figure = Figure::load(boss());
    let (_, stomp) = figure.set.find(Name::new("stomp")).expect("the move");
    let clip = figure.clip("stomp");
    let height = |tick: u32| figure.drawn(&clip, tick as usize, "foot.r", Vec3::ZERO).y;
    let planted = height(0) + 0.02;
    assert!(height(stomp.hitboxes[0].span.from) <= planted, "the hit starts with the foot in the air");
    let thud = stomp.cues.iter().find(|cue| cue.name() == Name::new("heavy_land")).expect("the thud").at;
    assert!(height(thud) <= planted, "the thud comes with the foot in the air");
    assert!(height(thud - 1) > planted, "the foot was down before the thud");
}

/// The boss charges in strides: a shoe that travels is off the floor for some of the way, and never slides
/// along it.
#[test]
fn a_charging_stride_lifts_the_foot() {
    let figure = Figure::load(boss());
    let clip = figure.clip("charge");
    let root = clip.root.as_ref().expect("it travels");
    let mut slides = Vec::new();
    for joint in ["foot.l", "foot.r"] {
        let at = |tick: usize| root.translation[tick] + figure.drawn(&clip, tick, joint, Vec3::ZERO);
        let floor = at(0).y + 0.05;
        // From the push-off to the last stride's landing. The stop after it skids.
        for tick in 28..43 {
            let (from, to) = (at(tick), at(tick + 1));
            let moved = from.distance(to);
            if from.y.max(to.y) < floor && moved > 0.1 {
                slides.push(format!("{joint} tick {tick}: {moved:.2} m"));
            }
        }
    }
    assert!(slides.is_empty(), "a shoe slides along the floor: {slides:#?}");
}

/// The gate's warden brings its blade down on the paving, and the stomp's dust and thud come with it: the cue
/// is on the tick of the clip whose tip is lowest, as the timeline plays it.
#[test]
fn the_gates_stomp_comes_as_the_blade_lands() {
    let text = std::fs::read_to_string(content().join("zones/lantern_ward/court_gate.timeline.ron"))
        .expect("the gate's timeline");
    let gate = TimelineDocument::from_ron(&text).expect("it reads");
    let chop = gate.characters.iter().flat_map(|track| &track.plays).find(|play| play.row == "overhead");
    let from = chop.expect("the warden's chop").from;
    let stomp = gate.cues.iter().find(|cue| cue.cue == "court_stomp").expect("the stomp").at;

    // Its blade's tip is 1.17 m from the slot, before the fighter's scale.
    let warden = Figure::load(("enemy", "warrior"));
    let clip = warden.clip("overhead");
    let height = |tick: &u16| warden.drawn(&clip, usize::from(*tick), "handslot.r", Vec3::Y * 1.17).y;
    let lands = (0..=clip.ticks).min_by(|a, b| height(a).total_cmp(&height(b))).expect("ticks");
    let lands = from + f32::from(lands) / TICK_HZ as f32;
    assert!((stomp - lands).abs() < 0.04, "the stomp is at {stomp} s, the blade lands at {lands} s");
}

/// Every file under the fighters' folders whose name ends with `suffix`, in order.
fn fighters_files(suffix: &str) -> Vec<PathBuf> {
    let folders = std::fs::read_dir(content().join("combat")).expect("the fighters' folders");
    let files = folders.map(|folder| folder.expect("a folder").path()).filter(|folder| folder.is_dir());
    let mut files: Vec<PathBuf> = files
        .flat_map(|folder| std::fs::read_dir(folder).expect("a fighter's files"))
        .map(|file| file.expect("a file").path())
        .filter(|file| file.to_string_lossy().ends_with(suffix))
        .collect();
    files.sort();
    files
}

fn text_of(path: &Path) -> &str {
    path.file_name().and_then(|name| name.to_str()).and_then(|name| name.split('.').next()).expect("a name")
}

/// How far what's drawn may be from what hits, at either end of a blow's capsule or in its middle, in metres.
const NEAR: f32 = 0.02;

/// Weapons that are drawn further than that from where they hit, by who holds one and in which move: how far, in
/// metres, which each may not pass. Every other one keeps to [`NEAR`].
///
/// The captain swings the warrior's sword on the warrior's paths, and is drawn bigger than they were cooked for.
/// Wren's staff hits from a few keys that point straight ahead, where the heroine's clips swing it 19 to 162 degrees
/// away. It's held in its middle and measured from its nearer end, so these say how far apart the ends are. At their
/// nearest the staff is 4 to 34 cm from the capsule's middle line, and in the capsule on 20 of the 27 ticks that hit.
const APART: [(&str, &str, f32); 7] = [
    ("captain", "swipe", 0.273),
    ("captain", "overhead", 0.442),
    ("captain", "lunge", 0.280),
    ("wren", "light_1", 1.136),
    ("wren", "light_2", 1.408),
    ("wren", "skill", 1.403),
    ("wren", "swap_in", 1.466),
];

/// What a hit path follows that is no weapon: the ground a blow shakes, a body that rams, a bare hand or foot.
const NO_WEAPON: [&str; 4] = ["ground", "body", "fist", "foot"];

/// A blow hits where its weapon is drawn: on every tick it's out, each capsule on a weapon's keyed path lies
/// along the weapon as the move's clip draws it. A path a cook bakes from its clip can't part from it.
#[test]
fn a_weapon_is_drawn_where_it_hits() {
    let clips: BTreeMap<AssetId, PathBuf> = fighters_files(".keypose.ron")
        .into_iter()
        .map(|path| (meta::read(&sidecar_path(&path)).expect("its sidecar").id, path))
        .collect();
    let kinds: Vec<(String, EnemyDocument)> = fighters_files(".enemy.ron")
        .iter()
        .map(|path| (text_of(path).to_owned(), std::fs::read_to_string(path).expect("a kind")))
        .map(|(name, text)| (name, EnemyDocument::parse(&text).expect("it parses")))
        .collect();
    let (mut far, mut held, mut blows) = (Vec::new(), Vec::new(), 0);
    for path in fighters_files(".moves.ron") {
        let document =
            MoveSetDocument::parse(&std::fs::read_to_string(&path).expect("the moves")).expect("they parse");
        let keyed = |name: Name| !NO_WEAPON.iter().any(|&other| name == Name::intern(other));
        if document.moves.iter().all(|mv| mv.motion.paths.iter().all(|path| !keyed(Name::intern(&path.name))))
        {
            continue;
        }
        let (folder, name) = (path.parent().expect("a folder"), text_of(&path));
        let figure = Figure::load((folder.file_name().and_then(|name| name.to_str()).expect("a name"), name));
        // How far along the weapon its path runs, from the slot that holds it, before the fighter's scale: either
        // way, for a staff held in its middle, whose ends look much the same.
        let ends: &[f32] = match name {
            "warrior" => &[0.6125],
            "lancer" => &[1.25],
            "wren" => &[0.6, -0.6],
            name if name == boss().1 => &[1.85],
            name => panic!("say where {name}'s weapon hits along it"),
        };
        let graph = std::fs::read(folder.join(format!("{name}.animgraph.ron"))).expect("its graph");
        let graph = anim_graph::read(&graph).expect("it reads");
        let rows = graph.layers.iter().find_map(|layer| match &layer.plays {
            LayerMotion::Combat(combat) => Some(&combat.moves),
            _ => None,
        });
        let id = meta::read(&sidecar_path(&path)).expect("its sidecar").id;
        // Everyone who fights with these moves, and how much bigger than the model each is drawn.
        let mut drawn: Vec<(&str, f32)> = kinds
            .iter()
            .filter(|(_, kind)| kind.moves == id)
            .map(|(who, kind)| (&**who, kind.look.scale))
            .collect();
        if drawn.is_empty() {
            drawn.push((name, 1.0));
        }
        for mv in figure.set.moves() {
            let blow = |hit: &&sapphire_moves::Hitbox| keyed(hit.path());
            let Some(first) = mv.hitboxes.iter().find(blow) else { continue };
            let row = rows.expect("it plays moves").iter().find(|row| Name::intern(&row.name) == mv.name());
            let plays = &row.unwrap_or_else(|| panic!("{name} draws no {}", first.path())).clip;
            let source =
                graph.clips.iter().find(|clip| clip.name == *plays).expect("the graph's clip").source;
            let clip = figure.clip_at(plays, &clips[&source]);
            for &(who, scale) in &drawn {
                let (mut worst, mut at) = (0.0_f32, 0);
                for hit in mv.hitboxes.iter().filter(blow) {
                    let Shape::Capsule { length, .. } = hit.shape else { panic!("a weapon is long") };
                    let table = mv.tables.path(hit.path()).expect("its path").samples();
                    for tick in hit.span.from..=hit.span.to {
                        let tick = tick as usize;
                        let sample = table[tick];
                        let on = |end: f32| {
                            Vec3::from(sample.translation)
                                + Quat::from_array(sample.rotation) * (Vec3::Y * end)
                        };
                        let slot = figure.drawn(&clip, tick, "handslot.r", Vec3::ZERO);
                        let tip = figure.drawn(&clip, tick, "handslot.r", Vec3::Y);
                        let way = (tip - slot).normalize();
                        let off = |along: f32| {
                            let way = way * along.signum();
                            [-0.5 * length, 0.0, 0.5 * length]
                                .map(|end| on(end).distance((slot + way * along.abs()) * scale + way * end))
                                .into_iter()
                                .fold(0.0, f32::max)
                        };
                        let nearer = ends.iter().map(|&along| off(along)).fold(f32::INFINITY, f32::min);
                        if nearer > worst {
                            (worst, at) = (nearer, tick);
                        }
                    }
                }
                blows += 1;
                let apart =
                    APART.iter().find(|(whose, which, _)| *whose == who && Name::intern(which) == mv.name());
                let report = format!("{who}'s {}: {worst:.3} m at tick {at}", mv.name());
                match apart {
                    Some(&(.., most)) if worst > most || worst <= NEAR => far.push(report),
                    Some(_) => held.push(report),
                    None if worst > NEAR => far.push(report),
                    None => {}
                }
            }
        }
    }
    assert!(blows > 0, "nobody holds a weapon");
    assert!(far.is_empty(), "drawn away from where they hit, or listed and near: {far:#?}");
    assert_eq!(held.len(), APART.len(), "one listed is gone, of these: {held:#?}");
}
