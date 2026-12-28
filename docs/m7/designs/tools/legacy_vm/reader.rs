// A deliberately closed reader for one fixture. The compiler feature is disabled.
use super::*;
#[allow(dead_code)]
#[path = "api.rs"]
mod api; // unmodified M6 binding bodies copied to the temporary build
use bevy_ecs::prelude::ResMut;
use sapphire_gameplay::replay::{SCENARIOS, find_scenario};
use sapphire_gameplay::script::HookEnding;
use sapphire_gameplay::{
    CombatSet, HookEvent, HookFrame, HookWants, ScriptScope, ScriptWorld, SimRng, StateHasher,
};
use sapphire_serialize::cooked::AlignedVec;
use std::{ffi::c_void, fs};

unsafe extern "C" {
    fn start_vm(boot: *const u8, nboot: usize, fight: *const u8, nfight: usize);
    fn bind_conditions(bytes: *const u8, len: usize);
    fn invoke(frame: *mut c_void, id: i32, tick: f64) -> i32;
    #[link_name = "interrupts"]
    fn read_count() -> u64;
    fn close_vm();
}

// The expected index is part of this binary and independent of the delivered files.
const PIN: &str = include_str!("index.txt");
fn reject(why: &str) -> ! {
    eprintln!("reject {why}");
    std::process::exit(2);
}

fn check_index() {
    if fs::read("index.txt").as_deref().ok() != Some(PIN.as_bytes()) {
        reject("index");
    }
}

fn check_bytes(role: &str, bytes: &[u8]) {
    let row = format!("{role} {} {}", bytes.len(), sha(bytes));
    if !PIN.lines().any(|line| line == row) {
        reject(role);
    }
}

fn verified(file: &str) -> Vec<u8> {
    verified_at(file, file)
}

fn verified_at(file: &str, path: &str) -> Vec<u8> {
    let data = fs::read(path).unwrap_or_else(|_| reject(file));
    check_bytes(&format!("asset-{file}"), &data);
    data
}

fn check_graph(graph: &Dialogue) {
    assert_eq!(graph.presentation.conditions, 2);
    check_bytes("source-generated", graph.presentation.source.as_bytes());
}

pub fn start() -> (Simulation, Dialogue) {
    check_index();
    let boot = verified("boot");
    let fight = verified("fight");
    let conditions = verified("conditions");
    let mut bytes = AlignedVec::<16>::new();
    bytes.extend_from_slice(&verified("guide.sdialogue"));
    let graph = Dialogue::read(&bytes).unwrap();
    check_graph(&graph);
    // The boot digest alone authorizes the exception. Never accept a policy from the asset.
    assert!(sapphire_bytecode::check(&boot).is_err());
    sapphire_bytecode::check(&fight).unwrap();
    sapphire_bytecode::check(&conditions).unwrap();
    // SAFETY: complete pinned M6 compiler outputs held through the synchronous loads.
    unsafe { start_vm(boot.as_ptr(), boot.len(), fight.as_ptr(), fight.len()) };
    let scenario = find_scenario(&SCENARIOS, "arena-skirmish").unwrap();
    let mut sim = Simulation::new(scenario.config);
    scenario.set_up(&mut sim).unwrap();
    sim.add_dialogue(graph.simulation.clone()).unwrap();
    sim.enable_scripts();
    let mut hash = StateHasher::new();
    hash.bytes(&fight);
    sim.scripts_mut().unwrap().bind(HookWants::default(), &[(ScriptScope::Fight, hash.finish())]);
    sim.scripts_mut().unwrap().set_beat_every(30);
    sim.scripts_mut().unwrap().frame_mut().set_names(vec![
        Name::new("ward_lit"),
        Name::new("ward_answered"),
        Name::new("overhead"),
    ]);
    sim.add_combat_system(CombatSet::Hooks, beat);
    // Explicit controls at the real frame boundary. The VM cannot invoke a random draw.
    sim.read_only_frame::<SimRng, _>(|_, frame| {
        let (mut rng, board) = (frame.rng, frame.board);
        let attempts: [fn(&mut HookFrame); 4] = [
            |f| api::set_board(f, 0., 7.),
            |f| api::set_flag(f, 1., 1.),
            |f| api::force_move(f, 2., 3.),
            |f| {
                api::random(f);
            },
        ];
        for attempt in attempts {
            frame.fault = false;
            attempt(frame);
            assert!(frame.fault && frame.queued().is_empty());
        }
        let mut after = frame.rng;
        assert_eq!((rng.unit_f32(), board), (after.unit_f32(), frame.board));
    })
    .unwrap();
    (sim, graph)
}

fn beat(mut scripts: ResMut<ScriptWorld>) {
    let event = scripts.events().next();
    if let Some(HookEvent::Beat { tick }) = event {
        assert_eq!(scripts.events().len(), 1);
        let frame = scripts.frame_mut();
        run(frame, -1, tick as f64);
        scripts.record_end(0, HookEnding::Returned);
    }
}

pub struct Set(Vec<Name>);

pub fn bind(sim: &Simulation, graph: &Dialogue) -> Set {
    check_index();
    check_bytes("asset-guide.sdialogue", &graph.to_cooked().unwrap());
    check_graph(graph);
    // Reopen the same pinned asset from a second delivery on reentry.
    let path = if sim.tick() == 1 { "conditions" } else { "reentry/conditions" };
    let code = verified_at("conditions", path);
    sapphire_bytecode::check(&code).unwrap();
    // SAFETY: same digest, owner and synchronous load rules as at boot.
    unsafe { bind_conditions(code.as_ptr(), code.len()) };
    Set(vec![Name::new("ward_lit"), Name::new("met_guide")])
}

pub fn ask(sim: &mut Simulation, set: &mut Set, id: ConditionId) -> bool {
    // SimRng is an existing resource for this API. Only the frame goes to the adapter.
    sim.read_only_frame::<SimRng, _>(|_, frame| {
        frame.swap_names(&mut set.0);
        let answer = run(frame, i32::from(id.0), 0.);
        frame.swap_names(&mut set.0);
        answer
    })
    .unwrap()
}

fn run(frame: &mut HookFrame, id: i32, tick: f64) -> bool {
    assert_eq!(frame.is_read_only(), id >= 0);
    frame.fault = false;
    // SAFETY: one synchronous borrow. No retained pointers, reentry or yields.
    let result = unsafe { invoke(std::ptr::from_mut(frame).cast(), id, tick) };
    assert!(!frame.fault);
    result != 0
}

// Only operations reached by these exact pinned chunks. No random draw entry point.
#[unsafe(no_mangle)]
unsafe extern "C" fn action(frame: *mut c_void, op: i32, a: f64, b: f64) -> f64 {
    // SAFETY: invoked synchronously from native.cpp on the same thread during run.
    let frame = unsafe { &mut *frame.cast::<HookFrame>() };
    match op {
        0 => return api::flag(frame, a),
        1 => api::set_board(frame, a, b),
        2 => api::set_flag(frame, a, b),
        3 => api::force_move(frame, a, b),
        _ => unreachable!(),
    }
    0.
}

pub fn interrupts() -> u64 {
    unsafe { read_count() }
}

pub fn finish(_: &Simulation) {
    unsafe { close_vm() }
}
