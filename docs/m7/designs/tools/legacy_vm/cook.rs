// Only the fixed engine file may enter the unscanned boot role.
use super::*;
use sapphire_gameplay::replay::find_scenario;
use sapphire_script::scenarios::{DIALOGUE_FLAG, FLAGS, SCRIPTED, WARD_GUIDE, ward_guide};
use sapphire_script::{ScriptVm, compile, cook, host_of, scan};
use std::fs;

const PRELUDE: &str = include_str!(concat!(env!("ENGINE"), "/crates/sapphire_script/src/prelude.luau"));
pub type Set = sapphire_script::ConditionSet;

pub fn start() -> (Simulation, Dialogue) {
    let graph = ward_guide();
    let source = graph.presentation.source.as_bytes();
    assert_eq!(graph.presentation.conditions, 2);
    let boot = compile::compile_unchecked(PRELUDE, compile::SHIPPING_LEVEL).unwrap();
    let findings = scan::scan(&boot).unwrap();
    assert!(findings.global_writes > 0 && findings.concats > 0);
    assert!(compile::check(&boot).is_err());
    assert!(cook(PRELUDE).is_err());
    let fight = cook(DIALOGUE_FLAG).unwrap();
    let conditions = cook(&graph.presentation.source).unwrap();
    let mut pin = String::from(
        "M6 a73ae4fcc6ec799488fe037bdacd6dceb476742e aarch64-apple-darwin\n\
         Luau 0.740 opt=1 debug=1 types=0 coverage=0 disabled=M6\n\
         boot EnginePreludeOnce before-freeze\n\
         fight LegacyM6V1 dialogue-flag Fight beat=30 ward_lit,ward_answered,overhead\n\
         conditions LegacyM6V1 WardGuide read-only count=2 0,1 ward_lit,met_guide\n",
    );
    writeln!(pin, "ordinary-boot-refused globals={} concats={}", findings.global_writes, findings.concats)
        .unwrap();
    for (name, text) in [
        ("prelude", PRELUDE),
        ("scenario", DIALOGUE_FLAG),
        ("registry", FLAGS),
        ("document", WARD_GUIDE),
        ("generated", &graph.presentation.source),
    ] {
        writeln!(pin, "source-{name} {} {}", text.len(), sha(text.as_bytes())).unwrap();
    }
    let bytes = graph.to_cooked().unwrap();
    for (name, data) in [
        ("boot", boot.as_slice()),
        ("fight", fight.as_ref()),
        ("conditions", conditions.as_ref()),
        ("guide.sdialogue", &bytes[..]),
    ] {
        writeln!(pin, "asset-{name} {} {}", data.len(), sha(data)).unwrap();
        fs::write(name, data).unwrap();
    }
    fs::write("index.txt", pin).unwrap();
    fs::write("generated.luau", source).unwrap(); // offline audit only
    let scenario = find_scenario(&SCRIPTED, "dialogue-flag").unwrap();
    let mut sim = Simulation::new(scenario.config);
    scenario.set_up(&mut sim).unwrap();
    (sim, graph)
}

pub fn bind(sim: &Simulation, graph: &Dialogue) -> Set {
    host_of(sim).bind_conditions(graph, "=dialogue 0").unwrap()
}

pub fn ask(sim: &mut Simulation, set: &mut Set, id: ConditionId) -> bool {
    sapphire_script::ask(sim, set, id)
}

pub fn interrupts() -> u64 {
    ScriptVm::interrupts()
}

pub fn finish(sim: &Simulation) {
    let stats = host_of(sim).stats();
    assert_eq!((stats.conditions_asked, stats.conditions_faulted), (8, 0));
    assert_eq!((stats.hooks_fired, stats.hooks_failed, stats.hooks_skipped), (2, 0, 0));
    assert_eq!(stats.hooks_over_budget, 0);
}
