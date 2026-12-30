//! What props sound like (M7 D3b), through the shipped table and cue documents, on a mock mixer: few of a falling stack's
//! landings, a loop on a crate for as long as it slides and on a barrel for as long as it rolls, wood and wicker by what
//! the zone says they're made of, and nothing of a prop that isn't on stage. None of it allocates once warmed.

#![allow(clippy::print_stdout, reason = "with --nocapture, how much of a falling stack is heard")]

mod support;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use sapphire_assets::AssetId;
use sapphire_audio::{
    AudioFrame, AudioSystem, CueRng, Emitter, EmitterId, Listener, MAX_EMITTERS, MockBackend, MockCall,
    VoiceParams,
};
use sapphire_camera::ShakeId;
use sapphire_core::Name;
use sapphire_core::alloc::{CountingAllocator, PER_THREAD_COUNTS, count_in_scope};
use sapphire_cues::{CueDispatcher, CueStep, HeardProp, MAX_RUBS, PropRubs, ShakeSink, Underfoot};
use sapphire_gameplay::{About, Prop, PropDesc, PropId, SimConfig, Simulation, TickActions};
use sapphire_ground::{Ground, GroundProp, PropNumber, RayTally, Weight};
use sapphire_math::{Mat4, Quat, Vec3};
use sapphire_physics::{ColliderId, Group, PhysicsWorld, Pose, Shape, StaticCollider, StaticShape};
use sapphire_time::ScaledClock;
use sapphire_vfx::{EffectLibrary as VfxLibrary, VfxBudget, VfxWorld};
use sapphire_world::screen_effects::{EffectLibrary as ScreenLibrary, EffectStack};
use sapphire_zone::{ArchivedCookedPropLook, CookedPropLook, SurfaceMap};

#[global_allocator]
static ALLOCATOR: CountingAllocator<std::alloc::System> = CountingAllocator::new(std::alloc::System);

const WICKER: Option<Name> = Some(Name::new("wicker"));

/// No prop shakes the camera.
struct Still;

impl ShakeSink for Still {
    fn fire_shake(&mut self, _: ShakeId, _: f32) {
        panic!("a prop's cue shakes nothing");
    }
}

struct Ears {
    cues: CueDispatcher,
    rubs: PropRubs,
    vfx: VfxWorld,
    screen: EffectStack,
    presets: ScreenLibrary,
    _clock: ScaledClock,
    audio: AudioSystem<MockBackend>,
    random: CueRng,
    emitters: Vec<Emitter>,
    /// The simulation waits, as a stage tells the mixer it does.
    held: bool,
    /// What each sound's file is called.
    files: HashMap<AssetId, String>,
    /// What's playing, as it last was told to.
    playing: BTreeMap<u32, (String, VoiceParams)>,
    /// Which of those wait where they are.
    waiting: BTreeSet<u32>,
}

impl Ears {
    fn new() -> Self {
        let table = sapphire_cues::default_table();
        let (effects, presets) = (VfxLibrary::default_effects(), ScreenLibrary::default_effects());
        let tuning = sapphire_camera::CameraTuning::default_tuning();
        let mut audio = AudioSystem::new(MockBackend::new());
        support::load_cue_documents(&mut audio);
        audio.backend_mut().reserve_calls(1 << 14);
        let _ = audio.backend_mut().take_calls();
        audio.backend_mut().reserve_calls(1 << 14);
        let mut clock = ScaledClock::new();
        let mut files = HashMap::new();
        name_sounds(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content"), &mut files);
        Self {
            cues: CueDispatcher::new(&table, &effects, &presets, &tuning).expect("resolves"),
            rubs: PropRubs::default(),
            vfx: VfxWorld::new(effects, VfxBudget::DESKTOP_LOW, 7),
            screen: EffectStack::new(clock.new_local_clock()),
            presets,
            _clock: clock,
            audio,
            random: CueRng::new(7),
            emitters: Vec::with_capacity(MAX_RUBS),
            held: false,
            files,
            playing: BTreeMap::new(),
            waiting: BTreeSet::new(),
        }
    }

    /// Fires what the last step told, as the app does after each. `made_of` is what they're all made of, or none of them is
    /// on stage.
    fn step(&mut self, sim: &Simulation, made_of: Option<Option<Name>>) {
        let prop_of = |_: PropId| made_of.map(|surface| HeardProp { surface });
        let mut step = CueStep {
            vfx: &mut self.vfx,
            screen: &mut self.screen,
            presets: &self.presets,
            shakes: &mut Still,
            view_projection: Mat4::IDENTITY,
            stand_of: &|_| None,
            prop_of: &prop_of,
        };
        self.cues.read_step(sim.tick(), sim.cues(), &mut step);
        let props: &[Prop] = if made_of.is_some() { sim.props() } else { &[] };
        self.emitters.clear();
        self.rubs.step(props.iter(), |_| made_of.flatten(), &mut self.cues, &mut self.emitters);
    }

    /// Ends the frame: the names of the sounds that started in it. One that isn't a loop is over at once.
    fn hear(&mut self) -> Vec<String> {
        for emitter in &mut self.emitters {
            emitter.held = self.held;
        }
        let frame = AudioFrame {
            cues: self.cues.sounds(),
            emitters: &self.emitters,
            ..AudioFrame::new(1.0 / 60.0, Listener::default())
        };
        self.audio.update(&frame, &mut self.random);
        self.cues.end_frame(1.0 / 60.0, &mut ());
        let mut started = Vec::new();
        for call in self.audio.backend_mut().take_calls() {
            match call {
                MockCall::StartVoice { slot, sound, params, looped, .. } => {
                    let name = self.files[&sound].clone();
                    started.push(name.clone());
                    if looped {
                        self.playing.insert(slot.0, (name, params));
                    } else {
                        self.audio.backend_mut().finish(slot);
                    }
                }
                MockCall::SetVoice { slot, params } => {
                    if let Some((_, now)) = self.playing.get_mut(&slot.0) {
                        *now = params;
                    }
                }
                MockCall::StopVoice { slot, .. } => {
                    self.playing.remove(&slot.0);
                    self.waiting.remove(&slot.0);
                }
                MockCall::FreezeVoice { slot, frozen: true } => {
                    self.waiting.insert(slot.0);
                }
                MockCall::FreezeVoice { slot, frozen: false } => {
                    self.waiting.remove(&slot.0);
                }
                _ => {}
            }
        }
        started
    }

    fn loops(&self) -> Vec<&str> {
        self.playing.values().map(|(name, _)| name.as_str()).collect()
    }
}

/// Every sound under `folder`, by its ID.
fn name_sounds(folder: &Path, files: &mut HashMap<AssetId, String>) {
    for entry in std::fs::read_dir(folder).expect("reads") {
        let path = entry.expect("reads").path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if path.is_dir() {
            name_sounds(&path, files);
        } else if let Some(name) = name.strip_suffix(".ogg.meta") {
            let sidecar = std::fs::read_to_string(&path).expect("reads");
            let id = sidecar.split('"').nth(3).expect("type, then id").parse().expect("an ID");
            files.insert(id, name.to_owned());
        }
    }
}

/// A floor at 0, 100 m each way.
fn floor() -> PhysicsWorld {
    let floor = StaticCollider {
        id: ColliderId(0),
        shape: StaticShape::Convex(Shape::Box { half_extents: Vec3::new(50.0, 0.5, 50.0) }),
        pose: Pose::new(Vec3::NEG_Y * 0.5, Quat::IDENTITY),
        memberships: Group::World.mask(),
    };
    PhysicsWorld::new(vec![floor], 2048).expect("a world")
}

fn on_the_floor() -> Simulation {
    let mut sim = Simulation::new(SimConfig::default());
    sim.set_physics_world(floor()).expect("no one's there yet");
    sim
}

const CRATE: Shape = Shape::Box { half_extents: Vec3::splat(0.4) };
const BARREL: Shape = Shape::Capsule { half_height: 0.25, radius: 0.3 };

/// Ten crates of 60 kg, a hand apart and each off its middle, which come down on each other.
fn falling_stack(sim: &mut Simulation) {
    for level in 0..10 {
        let aside = if level % 2 == 0 { 0.2 } else { -0.2 };
        let at = Vec3::new(aside, 1.0 + 0.95 * level as f32, 0.1 * level as f32);
        sim.add_prop(&PropDesc::new(CRATE, at, 60.0)).expect("there's room");
    }
}

/// Ten crates come down on each other in two seconds and more: dozens of landings, and no more than eight are heard in any
/// tenth of a second, or six at once.
#[test]
fn a_stack_of_ten_that_falls_gives_few_sounds() {
    let mut sim = on_the_floor();
    falling_stack(&mut sim);
    let mut ears = Ears::new();
    let (mut told, mut heard) = (0, Vec::new());
    for tick in 0..300 {
        sim.step(&TickActions::NEUTRAL);
        told += sim.cues().filter(|cue| matches!(cue.about, About::PropLanded(_))).count();
        ears.step(&sim, Some(None));
        heard.extend(ears.hear().iter().filter(|name| name.starts_with("impact")).map(|_| tick));
    }
    println!("{told} landings told of, sounds at {heard:?}");
    assert!(ears.cues.stats().knocks_held > 0, "some were held back");
    // A landing between two weights of wood is two sounds that blend.
    for from in 0..300 {
        let at_once = heard.iter().filter(|tick| (from..from + 6).contains(*tick)).count();
        assert!(at_once <= 8, "{at_once} from tick {from}: {heard:?}");
    }
    assert!((8..=60).contains(&heard.len()), "{} sounds", heard.len());
}

/// A crate that slides to a stop and a barrel that rolls to one each have one loop, which starts once, gets quieter as it
/// slows, and ends.
#[test]
fn what_slides_scrapes_and_what_rolls_rumbles_until_it_stops() {
    let on_its_side = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
    for (name, shape, rotation, height) in
        [("scrape", CRATE, Quat::IDENTITY, 0.4), ("roll", BARREL, on_its_side, 0.3)]
    {
        let mut sim = on_the_floor();
        let mut desc = PropDesc::new(shape, Vec3::new(0.0, height, 0.0), 60.0);
        desc.pose.rotation = rotation;
        let id = sim.add_prop(&desc).expect("there's room");
        for _ in 0..30 {
            sim.step(&TickActions::NEUTRAL);
        }
        let mut ears = Ears::new();
        let still = |sim: &Simulation| *sim.prop(id).expect("it's there");
        assert_eq!((still(&sim).slides, still(&sim).rolls), (0.0, 0.0));
        // What the simulation says of one that's sent off at 3 m/s and slows by 2 m/s².
        let (mut starts, mut levels) = (Vec::new(), Vec::new());
        for tick in 0..150_u32 {
            let speed = (3.0 - 2.0 * tick as f32 / 60.0).max(0.0);
            let mut prop = still(&sim);
            *(if name == "scrape" { &mut prop.slides } else { &mut prop.rolls }) = speed;
            ears.emitters.clear();
            ears.rubs.step([prop].iter(), |_| None, &mut ears.cues, &mut ears.emitters);
            starts.extend(ears.hear());
            if let Some((_, params)) = ears.playing.values().next() {
                levels.push(params.gain_db);
            }
        }
        assert_eq!(starts, [name], "it started once");
        assert!(levels.windows(2).all(|two| two[1] <= two[0] + 1.0e-3), "{name}: {levels:?}");
        assert!(levels[0] > levels[60] + 3.0, "{name}: {levels:?}");
        assert!(ears.loops().is_empty(), "it's over: {:?}", ears.loops());
        // One that's told of no more ends too, in the middle of its way.
        let mut prop = still(&sim);
        prop.slides = 3.0;
        ears.emitters.clear();
        ears.rubs.step([prop].iter(), |_| None, &mut ears.cues, &mut ears.emitters);
        ears.hear();
        assert_eq!(ears.loops().len(), 1);
        ears.emitters.clear();
        ears.rubs.step([].iter(), |_| None, &mut ears.cues, &mut ears.emitters);
        for _ in 0..30 {
            ears.hear();
        }
        assert!(ears.loops().is_empty(), "{:?}", ears.loops());
    }
}

/// Two crates that slide down a ramp and out over the floor, one from higher up. While the simulation waits, as it does for a
/// conversation, both scrapes wait. Then the one that still slides goes on, the same loop, and the one that has stopped ends.
#[test]
fn a_scrape_waits_with_the_simulation_and_goes_on_or_ends() {
    // From where the ramp meets the floor, up along it.
    let (steep, up) =
        (Quat::from_rotation_z(0.35), |far: f32| Vec3::new(0.35_f32.cos(), 0.35_f32.sin(), 0.0) * far);
    let start = || {
        let ramp = Shape::Box { half_extents: Vec3::new(4.0, 0.5, 4.0) };
        let slab = |id, shape, middle, rotation| StaticCollider {
            id: ColliderId(id),
            shape: StaticShape::Convex(shape),
            pose: Pose::new(middle, rotation),
            memberships: Group::World.mask(),
        };
        let floor = Shape::Box { half_extents: Vec3::new(50.0, 0.5, 50.0) };
        let slabs = vec![
            slab(0, floor, Vec3::NEG_Y * 0.5, Quat::IDENTITY),
            slab(1, ramp, up(4.0) + steep * (Vec3::NEG_Y * 0.5), steep),
        ];
        let mut sim = Simulation::new(SimConfig::default());
        sim.set_physics_world(PhysicsWorld::new(slabs, 2048).expect("a world")).expect("no one's there yet");
        let ids = [(6.0, -2.0), (1.5, 2.0)].map(|(far, aside)| {
            let at = up(far) + steep * (Vec3::Y * 0.4) + Vec3::Z * aside;
            let mut desc = PropDesc { friction: 0.02, ..PropDesc::new(CRATE, at, 60.0) };
            desc.pose.rotation = steep;
            sim.add_prop(&desc).expect("there's room")
        });
        (sim, ids)
    };
    let (mut sim, [_, near]) = start();
    let slides = |sim: &Simulation, id| sim.prop(id).expect("it's there").slides;
    let last = (1..900).filter(|_| {
        sim.step(&TickActions::NEUTRAL);
        slides(&sim, near) > 0.0
    });
    let last = last.last().expect("it slides");

    let (mut sim, [far, near]) = start();
    let mut ears = Ears::new();
    let mut starts = Vec::new();
    let step = |sim: &mut Simulation, ears: &mut Ears| -> Vec<String> {
        sim.step(&TickActions::NEUTRAL);
        ears.step(sim, Some(None));
        ears.hear().into_iter().filter(|name| name == "scrape").collect()
    };
    for _ in 1..=last {
        starts.extend(step(&mut sim, &mut ears));
    }
    assert!(slides(&sim, far) > 0.5 && slides(&sim, near) > 0.0);
    assert_eq!((starts.len(), ears.loops().len(), ears.waiting.len()), (2, 2, 0));
    ears.held = true;
    for _ in 0..120 {
        assert_eq!(ears.hear(), [""; 0]);
        assert_eq!((ears.loops().len(), ears.waiting.len()), (2, 2), "both wait");
    }
    ears.held = false;
    assert_eq!(step(&mut sim, &mut ears), [""; 0], "none starts over");
    assert_eq!(slides(&sim, near), 0.0, "it has stopped by now");
    assert_eq!(ears.waiting.len(), 0);
    for _ in 0..30 {
        assert_eq!(step(&mut sim, &mut ears), [""; 0]);
    }
    assert!(slides(&sim, far) > 0.1);
    assert_eq!(ears.loops().len(), 1, "only the one that still slides");
}

/// With every emitter taken a crate's scrape isn't heard, and it is as soon as one is free, while it still slides.
#[test]
fn a_scrape_starts_once_theres_room() {
    let mut sim = on_the_floor();
    sim.add_prop(&PropDesc::new(CRATE, Vec3::Y * 0.4, 60.0)).expect("there's room");
    sim.step(&TickActions::NEUTRAL);
    let mut prop = sim.props()[0];
    prop.slides = 2.0;
    let mut ears = Ears::new();
    for (actors, heard) in
        [(MAX_EMITTERS, 0), (MAX_EMITTERS, 0), (MAX_EMITTERS - 1, 1), (MAX_EMITTERS - 1, 0)]
    {
        ears.emitters.clear();
        ears.emitters.extend((1..=actors as u32).map(|id| Emitter::new(EmitterId(id), Vec3::ZERO, false)));
        ears.rubs.step([prop].iter(), |_| None, &mut ears.cues, &mut ears.emitters);
        assert_eq!(ears.hear().len(), heard, "among {actors}");
    }
    // Two steps in one frame ask once, and one that ends and starts between them is the one that played.
    for _ in 0..2 {
        ears.rubs.step([prop].iter(), |_| None, &mut ears.cues, &mut ears.emitters);
    }
    assert_eq!(ears.cues.sounds().len(), 1);
}

/// Of many that slide the two loudest are heard, and one that's only a little louder doesn't take the place of another.
#[test]
fn only_the_loudest_are_heard_sliding() {
    let mut sim = on_the_floor();
    for at in 0..6 {
        let at = Vec3::new(2.0 * at as f32, 0.4, 0.0);
        sim.add_prop(&PropDesc::new(CRATE, at, 60.0)).expect("there's room");
    }
    sim.step(&TickActions::NEUTRAL);
    let mut ears = Ears::new();
    let mut all: Vec<Prop> = sim.props().to_vec();
    let mut heard = |all: &[Prop]| -> Vec<f32> {
        ears.emitters.clear();
        ears.rubs.step(all.iter(), |_| None, &mut ears.cues, &mut ears.emitters);
        let mut at: Vec<f32> = ears.emitters.iter().map(|emitter| emitter.position.x.round()).collect();
        at.sort_by(f32::total_cmp);
        at
    };
    for (prop, speed) in all.iter_mut().zip([1.0, 0.0, 3.0, 2.0, 0.05, 1.1]) {
        prop.slides = speed;
    }
    assert_eq!(heard(&all), [4.0, 6.0]);
    all[0].slides = 2.5;
    assert_eq!(heard(&all), [4.0, 6.0], "a little louder than one of them");
    all[0].slides = 3.5;
    assert_eq!(heard(&all), [0.0, 4.0], "much louder");
}

/// What it's made of, as its zone's document says, is what's heard. With nothing said it's wood.
#[test]
fn what_a_prop_is_made_of_is_heard() {
    for (made_of, sound) in
        [(None, "impactWood"), (Some(Name::new("wood")), "impactWood"), (WICKER, "impactSoft")]
    {
        let mut sim = on_the_floor();
        sim.add_prop(&PropDesc::new(CRATE, Vec3::Y * 1.5, 20.0)).expect("there's room");
        let mut ears = Ears::new();
        let mut heard = Vec::new();
        for _ in 0..90 {
            sim.step(&TickActions::NEUTRAL);
            ears.step(&sim, Some(made_of));
            heard.extend(ears.hear());
        }
        assert!(
            !heard.is_empty() && heard.iter().all(|name| name.starts_with(sound)),
            "{made_of:?}: {heard:?}"
        );
    }
}

/// A prop of a zone that isn't on stage makes no sound, nor does it count for those that are.
#[test]
fn what_is_off_stage_is_silent() {
    let mut sim = on_the_floor();
    falling_stack(&mut sim);
    let mut ears = Ears::new();
    for _ in 0..200 {
        sim.step(&TickActions::NEUTRAL);
        ears.step(&sim, None);
        assert_eq!(ears.hear(), [""; 0]);
        assert!(ears.emitters.is_empty());
    }
    assert_eq!(ears.cues.stats().knocks_held, 0);
}

/// A foot on a crate hears what the crate is made of, and leaves no print on it.
#[test]
fn a_foot_on_a_crate_hears_wood() {
    let looks: Vec<CookedPropLook> = [(7, Some("wood")), (3, Some("wicker")), (5, None)]
        .map(|(id, surface): (u64, Option<&str>)| CookedPropLook {
            id,
            mesh: AssetId::from_bytes([1; 16]),
            surface: surface.map(str::to_owned),
        })
        .into();
    let bytes = rkyv::to_bytes::<rkyv::rancor::Error>(&looks).expect("archives");
    let looks =
        rkyv::access::<rkyv::vec::ArchivedVec<ArchivedCookedPropLook>, rkyv::rancor::Error>(&bytes).unwrap();
    let surfaces = SurfaceMap::default().with_props(looks);
    let mut ground = Ground::on(&floor());
    ground.place_props(|props| {
        for (at, named) in [Some(7), Some(3), Some(5), None].into_iter().enumerate() {
            let put = props.put(&GroundProp {
                number: PropNumber(at as u64),
                named,
                shape: CRATE,
                pose: Pose::new(Vec3::new(2.0 * at as f32, 0.4, 0.0), Quat::IDENTITY),
                velocity: Vec3::ZERO,
                spin: Vec3::ZERO,
                weight: Weight::Heavy,
            });
            assert!(put.is_ok(), "{put:?}");
        }
    });
    let underfoot = Underfoot { ground: &ground, surfaces: &surfaces, layers: None };
    let on = |x: f32| {
        let footing = underfoot.footing(Vec3::new(x, 0.85, 0.0), &mut RayTally::default()).expect("a top");
        assert!((footing.at.y - 0.8).abs() < 0.02, "{footing:?}");
        assert!(footing.ground.is_none_or(|ground| ground.print.is_none() && !ground.terrain));
        footing.ground.map(|ground| ground.name)
    };
    assert_eq!([on(0.0), on(2.0), on(4.0), on(6.0)], [Some(Name::new("wood")), WICKER, None, None]);
}

/// A step's knocks, landings, sliding and rolling, with as many props as a world holds.
#[test]
fn a_step_with_every_prop_allocates_nothing() {
    if !PER_THREAD_COUNTS {
        return;
    }
    let mut sim = on_the_floor();
    for at in 0..sapphire_zone::props::MAX_PROPS {
        let place = Vec3::new((at % 16) as f32, 1.0 + 0.02 * at as f32, (at / 16) as f32);
        sim.add_prop(&PropDesc::new(CRATE, place, 60.0)).expect("there's room");
    }
    let mut ears = Ears::new();
    let mut run = |from: u32| {
        let mut landed = 0;
        for tick in from..from + 60 {
            sim.step(&TickActions::NEUTRAL);
            landed += sim.cues().count();
            let ((), counts) = count_in_scope(|| {
                ears.step(&sim, Some(WICKER));
                ears.cues.end_frame(1.0 / 60.0, &mut ());
            });
            assert!(tick < 10 || counts.allocations == 0, "tick {tick}: {counts:?}");
        }
        landed
    };
    assert!(run(0) + run(60) > 60, "they came down");
}
