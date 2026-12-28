// Same input and observations in two processes. Only the oracle links sapphire_script.
#[cfg(cooker)]
#[path = "cook.rs"]
mod host;
#[cfg(not(cooker))]
#[path = "reader.rs"]
mod host;

use sapphire_core::{Name, alloc::CountingAllocator};
use sapphire_dialogue::{ConditionId, Dialogue, DialogueWalk, DialogueWorld, EffectId};
use sapphire_gameplay::{DialogueEffect, DialogueId, Simulation, TickActions};
use sha2::{Digest, Sha256};
use std::alloc::System;
use std::fmt::Write;

#[global_allocator]
static ALLOCATOR: CountingAllocator<System> = CountingAllocator::new(System);

fn sha(bytes: &[u8]) -> String {
    let mut hex = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        write!(hex, "{byte:02x}").unwrap();
    }
    hex
}

struct Talk<'a> {
    sim: &'a mut Simulation,
    set: host::Set,
}

impl DialogueWorld for Talk<'_> {
    fn ask(&mut self, id: ConditionId) -> bool {
        let before = (self.sim.checksum(), self.sim.tables_hash());
        let count = host::interrupts();
        let answer = host::ask(self.sim, &mut self.set, id);
        let spent = host::interrupts() - count;
        assert_eq!(before, (self.sim.checksum(), self.sim.tables_hash()));
        println!("ask {} {} {spent}", id.0, u8::from(answer));
        answer
    }

    fn apply(&mut self, effect: EffectId) {
        println!("effect {}", effect.0);
        self.sim.apply_dialogue_effect(DialogueEffect { dialogue: DialogueId::from_raw(0), effect }).unwrap();
    }
}

fn visit(sim: &mut Simulation, graph: &Dialogue, again: bool) {
    let before = (sim.checksum(), sim.tables_hash());
    let set = host::bind(sim, graph);
    assert_eq!(before, (sim.checksum(), sim.tables_hash()));
    let mut talk = Talk { sim, set };
    assert_eq!(talk.ask(ConditionId(0)), again);
    assert_eq!(talk.ask(ConditionId(1)), !again);
    let mut walk = DialogueWalk::begin(graph, &mut talk);
    assert!(walk.next(graph, &mut talk));
    let choices: Vec<_> = walk.view(graph).unwrap().choices.iter().flatten().map(|c| c.line).collect();
    println!("choices {}", choices.join(" "));
    assert_eq!(choices.len(), 2 + usize::from(again));
    assert!(walk.choose(graph, u8::from(again), &mut talk));
    if !again {
        assert_eq!(walk.view(graph).unwrap().line, "dialogue-guide-thanks");
        assert!(walk.next(graph, &mut talk));
    }
    assert_eq!(walk.view(graph).unwrap().line, "dialogue-guide-farewell");
    assert!(walk.next(graph, &mut talk) && walk.is_over());
    assert_eq!(talk.sim.tables_hash(), before.1);
}

fn main() {
    let (mut sim, graph) = host::start();
    let tables = sim.tables_hash();
    println!("tables {tables:016x} initial {:016x}", sim.checksum());
    for tick in 0..61 {
        assert_eq!(sim.tick(), tick);
        match tick {
            1 => visit(&mut sim, &graph, false),
            31 => visit(&mut sim, &graph, true),
            _ => {}
        }
        let count = host::interrupts();
        sim.step(&TickActions::NEUTRAL);
        let spent = host::interrupts() - count;
        let scripts = sim.scripts().unwrap();
        assert_eq!(sim.tables_hash(), tables);
        assert_eq!(scripts.events_dropped(), 0);
        println!(
            "step {} {:016x} {:016x} {} {} {} {spent}",
            sim.tick(),
            sim.checksum(),
            scripts.digest(),
            scripts.board()[0],
            scripts.board()[1],
            scripts.commands_applied()
        );
    }
    assert_eq!(sim.scripts().unwrap().commands_applied(), 2);
    assert_eq!(&sim.scripts().unwrap().board()[..2], &[1., 30.]);
    for name in ["ward_lit", "met_guide", "ward_answered"] {
        assert_eq!(sim.flags().get(Name::new(name)), 1);
    }
    assert!(sapphire_core::alloc::is_installed());
    assert_eq!(sim.stats().allocations, 0);
    host::finish(&sim);
}
