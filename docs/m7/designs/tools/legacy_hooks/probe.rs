//! Run only through run.py, inside a temporary copy of the pinned M6 workspace.
use sapphire_core::Name;
use sapphire_gameplay::replay::{SCENARIOS, find_scenario};
use sapphire_gameplay::{ScriptScope, Simulation, TickActions};
use sapphire_script::{Limits, ScriptHost, attach, cook, host_of};
use sapphire_time::ScaleSource;

fn start(fight: &str, kind: Option<&str>, kind_first: bool) -> Simulation {
    let scene = if kind.is_some() {
        "ward-market"
    } else {
        "arena-skirmish"
    };
    let scenario = find_scenario(&SCENARIOS, scene).unwrap();
    let (mut sim, _) = scenario.start(scenario.config).unwrap();
    let mut host = ScriptHost::new(Limits::default()).unwrap();
    let bind_fight = |h: &mut ScriptHost| h.bind(&cook(fight).unwrap(), "=fight").unwrap();
    if !kind_first {
        bind_fight(&mut host);
    }
    if let Some(script) = kind {
        let scope = ScriptScope::Kind(scenario.set_of("warrior.moves.ron").unwrap());
        host.bind_for(scope, &cook(script).unwrap(), "=kind")
            .unwrap();
    }
    if kind_first {
        bind_fight(&mut host);
    }
    host.beat_every(1);
    attach(&mut sim, host);
    sim
}

// A returned hook with a frame fault rolls back without increasing hooks_failed.
fn step(sim: &mut Simulation, applied: u64, discarded: u64) {
    sim.step(&TickActions::default());
    let scripts = sim.scripts().unwrap();
    let stats = host_of(sim).stats();
    assert_eq!(scripts.commands_applied(), applied);
    assert_eq!(stats.commands_discarded, discarded);
    assert_eq!(stats.hooks_failed, 0);
    assert_eq!(stats.hooks_over_budget, 0);
    assert_eq!(stats.hooks_skipped, 0);
    assert_eq!(scripts.events_dropped(), 0);
}

fn boundaries() {
    let fight = "return {on_beat=function(t)
        if t>=2 then
            sapphire.set_board(0,33)
            for i=1,math.floor((t-2)/2) do sapphire.mark(i) end
        end
    end}";
    for call in ["set_flag(1,-7)", "slow_motion(500,2)", "slow_motion(3,2)"] {
        let kind = format!(
            "return {{names={{'ward_lit'}},on_beat=function(t)
            if t>=2 then
                sapphire.set_board(0,77)
                for i=1,64-math.floor((t-2)/2)+(t%2) do sapphire.{call} end
            end
        end}}"
        );
        let mut sim = start(fight, Some(&kind), false);
        step(&mut sim, 0, 0);
        let mut applied = 0;
        let mut discarded = 0;
        for prior in 0..=64 {
            for overflow in [false, true] {
                applied += if overflow { prior } else { 64 };
                discarded += if overflow { 64 - prior } else { 0 };
                step(&mut sim, applied, discarded);
                assert_eq!(
                    sim.scripts().unwrap().board()[0],
                    if overflow { 33. } else { 77. },
                    "{call} prior={prior} overflow={overflow}"
                );
            }
        }
        let stats = host_of(&sim).stats();
        assert_eq!((applied, discarded), (6240, 2080));
        assert_eq!(stats.hooks_fired, 262);
        println!(
            "queue {call} cases=130 applied={applied} discarded={discarded} digest={:016x}",
            sim.scripts().unwrap().digest()
        );
    }
}

fn typed() {
    // Surround each command with marks. A non-number faults and substitutes zero.
    // In a valid value position that queues a third command before rollback.
    let controls = [
        ("set_flag(1,-2147483648)", true, 0, false, Some(i32::MIN)),
        ("set_flag(1,2147483647)", true, 0, false, Some(i32::MAX)),
        ("set_flag(1,-2147483649)", false, 2, false, None),
        ("set_flag(1,2147483648)", false, 2, false, None),
        ("set_flag(1,1.5)", false, 2, false, None),
        ("set_flag(1,'7')", false, 3, false, None),
        ("set_flag(1,false)", false, 3, false, None),
        ("set_flag(false,7)", false, 2, false, None),
        ("slow_motion(1,65535)", true, 0, true, None),
        ("slow_motion(1000,0)", true, 0, false, None),
        ("slow_motion(4294967295,65535)", true, 0, false, None),
        ("slow_motion(4294967296,0)", false, 2, false, None),
        ("slow_motion(1,65536)", false, 2, false, None),
        ("slow_motion(-1,1)", false, 2, false, None),
        ("slow_motion(1,-1)", false, 2, false, None),
        ("slow_motion(false,2)", false, 3, false, None),
        ("slow_motion(500,'3')", false, 3, false, None),
    ];
    assert_eq!(controls.len(), 17);
    for (call, accepted, discarded, running, value) in controls {
        let script = format!(
            "return {{names={{'ward_lit'}}, on_beat=function(t)
            if t==2 then
                sapphire.set_board(0,77)
                sapphire.mark(11)
                sapphire.{call}
                sapphire.mark(22)
            end
        end}}"
        );
        let mut sim = start(&script, None, false);
        step(&mut sim, 0, 0);
        let applied = if accepted { 3 } else { 0 };
        step(&mut sim, applied, discarded);
        assert!(!sim.slow_motion().is_running());
        step(&mut sim, applied, discarded);
        let scripts = sim.scripts().unwrap();
        assert_eq!(
            scripts.board()[0],
            if accepted { 77. } else { 0. },
            "{call}"
        );
        assert_eq!(sim.slow_motion().is_running(), running, "{call}");
        assert_eq!(sim.slow_motion().refused(), 0);
        assert_eq!(sim.flags().len(), usize::from(value.is_some()));
        assert_eq!(
            sim.flags().get(Name::new("ward_lit")),
            value.unwrap_or_default()
        );
        println!(
            "typed {call} applied={applied} discarded={discarded} digest={:016x}",
            scripts.digest()
        );
    }
}

fn full_flags() {
    let names = (1..=257)
        .map(|i| format!("'flag_{i}'"))
        .collect::<Vec<_>>()
        .join(",");
    let script = format!(
        "return {{names={{{names}}}, on_beat=function(t)
        if t>=2 and t<=5 then
            local high=256-(t-2)*64
            for i=high,high-63,-1 do sapphire.set_flag(i,0) end
        elseif t==6 then
            sapphire.set_flag(257,0)
            sapphire.set_flag(256,-3)
            sapphire.set_flag(257,5)
        elseif t==7 or t==8 then
            sapphire.set_board(0,sapphire.flag(256))
            sapphire.set_board(1,sapphire.flag(257))
            if t==7 then
                for i=1,65 do sapphire.set_flag(257,1) end
            end
        end
    end}}"
    );
    let mut sim = start(&script, None, false);
    for tick in 1..=8 {
        let used = usize::min(tick - 1, 4) * 64;
        step(
            &mut sim,
            if tick >= 6 { 259 } else { used as u64 },
            if tick >= 7 { 64 } else { 0 },
        );
        assert_eq!(sim.flags().len(), used);
        assert_eq!(sim.flags().refused(), if tick >= 6 { 2 } else { 0 });
        let board = sim.scripts().unwrap().board();
        assert_eq!(board[0], if tick == 8 { -3. } else { 0. });
        assert_eq!(board[1], 0.);
    }
    println!(
        "full flags=256 refused=2 applied=259 discarded=64 digest={:016x}",
        sim.scripts().unwrap().digest()
    );
}

fn aliases(kind_first: bool) -> u64 {
    let fight = "return {names={'ward_lit','ward_answered'},on_beat=function(t)
        if t==2 then
            sapphire.set_board(0,33)
            sapphire.set_flag(1,-7)
        elseif t==3 then
            sapphire.set_board(3,sapphire.flag(1))
            sapphire.set_board(4,sapphire.flag(2))
        end
    end}";
    let kind = "return {names={'ward_answered','ward_lit'},on_beat=function(t)
        if t==2 then
            sapphire.set_board(1,sapphire.board(0))
            sapphire.set_board(2,sapphire.flag(2))
            sapphire.set_flag(1,19)
        elseif t==3 then
            sapphire.set_board(5,sapphire.flag(1))
            sapphire.set_board(6,sapphire.flag(2))
        end
    end}";
    let mut sim = start(fight, Some(kind), kind_first);
    step(&mut sim, 0, 0);
    step(&mut sim, 2, 0);
    assert_eq!(sim.flags().len(), 2);
    assert_eq!(sim.flags().get(Name::new("ward_lit")), -7);
    assert_eq!(sim.flags().get(Name::new("ward_answered")), 19);
    step(&mut sim, 2, 0);
    let scripts = sim.scripts().unwrap();
    assert_eq!(scripts.board()[..7], [33., 33., 0., -7., 19., 19., -7.]);
    scripts.digest()
}

fn clocks() {
    for (rate, effective) in [(3, 1000), (500, 500), (1000, 1000)] {
        let script = format!(
            "return {{on_beat=function(t)
            if t==2 then sapphire.slow_motion({rate},2) end
        end}}"
        );
        let mut sim = start(&script, None, false);
        for tick in 1..=6 {
            step(&mut sim, u64::from(tick >= 2), 0);
            let delta = sim.world_clock_mut().0.last_delta().as_subticks();
            assert_eq!(
                delta,
                if (4..=5).contains(&tick) {
                    effective
                } else {
                    1000
                }
            );
            assert_eq!(
                sim.slow_motion().is_running(),
                rate != 3 && (3..=4).contains(&tick)
            );
            assert_eq!(sim.slow_motion().refused(), 0);
        }
        println!(
            "clock rate={rate} effective={effective} digest={:016x}",
            sim.scripts().unwrap().digest()
        );
    }
}

// Seven neutral scales leave one slot. With eight, only the later request
// can succeed after we free one slot between ticks 3 and 4.
fn scale_pressure() {
    let script = "return {on_beat=function(t)
        if t==2 then sapphire.slow_motion(500,2) end
        if t==3 then sapphire.slow_motion(250,1) end
    end}";
    for occupied in [7, 8] {
        let mut sim = start(script, None, false);
        step(&mut sim, 0, 0);
        step(&mut sim, 1, 0);
        let mut last = None;
        for _ in 0..occupied {
            last = Some(
                sim.world_clock_mut()
                    .0
                    .push_scale(ScaleSource::Cinematic, 1000)
                    .unwrap(),
            );
        }
        step(&mut sim, 2, 0);
        assert_eq!(sim.world_clock_mut().0.scales().len(), 8);
        assert_eq!(sim.slow_motion().is_running(), occupied == 7);
        assert_eq!(sim.slow_motion().refused(), u64::from(occupied == 8));
        if occupied == 8 {
            sim.world_clock_mut().0.pop_scale(last.unwrap()).unwrap();
        }
        let deltas = [if occupied == 7 { 500 } else { 1000 }, 250, 1000];
        for (i, delta) in deltas.iter().enumerate() {
            step(&mut sim, 2, 0);
            assert_eq!(sim.world_clock_mut().0.last_delta().as_subticks(), *delta);
            assert_eq!(
                sim.world_clock_mut().0.scales().len(),
                if i == 0 { 8 } else { 7 }
            );
            assert_eq!(sim.slow_motion().is_running(), i == 0);
            assert_eq!(sim.slow_motion().refused(), u64::from(occupied == 8));
        }
        println!(
            "scales occupied={occupied} deltas={deltas:?} refused={}",
            sim.slow_motion().refused()
        );
    }
}

fn main() {
    boundaries();
    typed();
    full_flags();
    let digest = aliases(false);
    assert_eq!(digest, aliases(true));
    println!("aliases digest={digest:016x}");
    clocks();
    scale_pressure();
    println!("verified queue=390 typed=17 full=1 aliases=2 clocks=3 pressure=2");
}
