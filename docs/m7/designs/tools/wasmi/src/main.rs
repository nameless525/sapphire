//! Isolated M7 Wasmi experiment. No arbitrary module input or imports.
mod meter;
use wasmi::{
    CompilationMode, Config, Engine, Global, Linker, Memory, Module, Store, TrapCode, TypedFunc,
    Val,
};

const FUEL: u64 = 900;
const REGISTRATION_FUEL: u64 = 2048;
const WARM_LOCALS: u8 = 24;
const STEPS: u64 = 1024;
// Retired window, kept so that the fixture matches the recorded arm64.txt: the current guest window is
// 0x1000..0x1480 with the board at 0x1080 (see guest_reset.rs). This probe measures only the engine.
const BOARD: usize = 0x1f00;
const SCRATCH: usize = 0x3000;
const EXPORT: &str = "sapphire_tick_batch";

fn section(bytes: &mut Vec<u8>, id: u8, payload: &[u8]) {
    assert!(payload.len() < 128);
    bytes.extend([id, payload.len() as u8]);
    bytes.extend(payload);
}

// A fixed Memory32 and a single (i32, i32) -> i32 function. Hand-encode the
// three fixtures so the interpreter build needs no WAT parsing dependency.
fn fixture(size: usize, writer: bool) -> Vec<u8> {
    let mut wasm = b"\0asm\x01\0\0\0".to_vec();
    section(&mut wasm, 1, &[1, 0x60, 2, 0x7f, 0x7f, 1, 0x7f]);
    section(&mut wasm, 3, &[1, 0]);
    // flags 9: min, max, page_size_log2=0; flags 1: standard 64 KiB.
    let limits: &[u8] = match size {
        12288 => &[1, 9, 0x80, 0x60, 0x80, 0x60, 0],
        32768 => &[1, 9, 0x80, 0x80, 2, 0x80, 0x80, 2, 0],
        65536 => &[1, 1, 1, 1],
        _ => unreachable!(),
    };
    section(&mut wasm, 5, limits);
    let mut exports = b"\x02\x06memory\x02\x00".to_vec();
    exports.push(EXPORT.len() as u8);
    exports.extend(EXPORT.as_bytes());
    exports.extend([0, 0]);
    section(&mut wasm, 7, &exports);

    // Return zero commands iff count=1, low tick=snap_rev, and the mirrored
    // header and one synthetic event word both match their arguments.
    let mut code = vec![1, 0, 0, 0x20, 0, 0x41, 1, 0x73]; // count xor 1
    for (addr, arg) in [(0x1000usize, 1), (0x101c, 1), (0x1100, 0)] {
        code.extend([
            0x41,
            0,
            0x28,
            2,
            (addr as u8 & 127) | 128,
            (addr >> 7) as u8,
        ]);
        code.extend([0x20, arg, 0x73, 0x72]); // OR in (load xor arg)
    }
    if writer {
        code.extend([0x41, 0, 0x41, 0, 0x2d, 0, 0x80, 0x3e]); // load8_u at 0x1f00
        code.extend([0x41, 1, 0x6a, 0x3a, 0, 0x80, 0x3e]); // add 1, store8
    }
    code.push(0x0b);
    code[1] = (code.len() - 2) as u8;
    section(&mut wasm, 10, &code);
    wasm
}

struct Guest {
    mem: Memory,
    call: TypedFunc<(i32, i32), i32>,
    writer: bool,
}

fn step(store: &mut Store<()>, guests: &[Guest], n: u64) -> u64 {
    let tick = u32::MAX as u64 + n;
    let rev = tick as u32;
    let mut spent = 0u64;
    for g in guests {
        let m = g.mem.data_mut(&mut *store);
        m[0x1000..BOARD].fill(0);
        m[0x2000..].fill(0); // no active data segments
        m[0x1000..0x1008].copy_from_slice(&tick.to_le_bytes());
        m[0x101c..0x1020].copy_from_slice(&rev.to_le_bytes());
        m[0x1100..0x1104].copy_from_slice(&1u32.to_le_bytes());
        // Strict per-guest fuel isolation (m7-d32): grant fresh budget before each guest
        // and zero residual fuel immediately on return so fuel never leaks across guests.
        store.set_fuel(FUEL).unwrap();
        assert_eq!(g.call.call(&mut *store, (1, rev as i32)).unwrap(), 0);
        let left = store.get_fuel().unwrap();
        store.set_fuel(0).unwrap();
        spent += FUEL - left;
        let expected = if g.writer { (n + 1) as u8 } else { 0 };
        assert_eq!(g.mem.data(&*store)[BOARD], expected);
    }
    spent
}

fn run(size: usize, count: usize, stack: Stack, warm_up: bool) {
    // Source bytes are offline inputs, excluded from allocator deltas.
    let reader = fixture(size, false);
    let writer = fixture(size, true);
    let prelude = depth_fixture(WARM_LOCALS);
    let baseline = meter::begin();
    let engine = engine(stack);
    let depth = warm_up.then(|| prewarm(&engine, &prelude));
    let ready = meter::sample().since(baseline);
    let mut store = Store::new(&engine, ());
    let linker = Linker::new(&engine);
    let mut guests = Vec::with_capacity(count);
    for i in 0..count {
        let write = i < count / 2;
        let module = Module::new(&engine, if write { &writer[..] } else { &reader[..] }).unwrap();
        let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
        let mem = instance.get_memory(&store, "memory").unwrap();
        assert_eq!(mem.data(&store).len(), size);
        let call = instance.get_typed_func(&store, EXPORT).unwrap();
        guests.push(Guest {
            mem,
            call,
            writer: write,
        });
    }
    let usage = meter::sample().since(baseline);
    let registered = meter::begin(); // reset peak at the registration boundary
    let fuel = step(&mut store, &guests, 0);
    // One entry charge plus 18 operator units per reader and six extra per writer.
    assert_eq!(fuel, count as u64 / 2 * (19 + 25));
    let first = meter::sample();
    let Some(depth) = depth else {
        let growth = first.since(registered);
        assert!(
            growth.requests > 0,
            "cold allocation control lost sensitivity"
        );
        assert_eq!(step(&mut store, &guests, 1), fuel);
        assert_eq!(meter::sample(), first);
        println!("cold {count}x{size} stack={stack:?} fuel={fuel} first={growth:?}");
        return;
    };
    assert_eq!(first, registered);

    // Measure the exact cost of one reader to set a nonzero budget one short.
    let reader = &guests[count / 2].call;
    store.set_fuel(FUEL).unwrap();
    assert_eq!(reader.call(&mut store, (1, -1)).unwrap(), 0);
    let cost = FUEL - store.get_fuel().unwrap();
    store.set_fuel(0).unwrap();
    assert_eq!(cost, 19);
    assert_eq!(meter::sample(), first);

    for n in 1..=STEPS {
        assert_eq!(step(&mut store, &guests, n), fuel);
    }
    let warm = meter::sample();
    assert_eq!(warm, first);

    let args = (1, STEPS as i32 - 1);
    for budget in [0, cost - 1] {
        for _ in 0..STEPS {
            store.set_fuel(budget).unwrap();
            let error = reader.call(&mut store, args).unwrap_err();
            assert_eq!(error.as_trap_code(), Some(TrapCode::OutOfFuel));
            drop(error);
            // Failed entry blocks keep the unspent balance. Test the trap itself.
            assert_eq!(store.get_fuel().unwrap(), budget);
        }
        assert_eq!(meter::sample(), warm);
        store.set_fuel(cost).unwrap();
        assert_eq!(reader.call(&mut store, args).unwrap(), 0);
        assert_eq!(store.get_fuel().unwrap(), 0);
    }
    let fault = meter::sample();
    assert_eq!(fault, warm);

    let linear = size * count;
    println!(
        "{count}x{size} stack={stack:?} depth_checks={depth:?} prewarm_live={} prewarm_peak={} linear={linear} scratch_each={} rounded16k={} live={} peak={} live_less_linear={} setup_requests={} setup_deallocs={} fuel={fuel} cost={cost} first={:?} warm={:?} faults={:?}",
        ready.live,
        ready.peak,
        size - SCRATCH,
        size.next_multiple_of(16384) * count,
        usage.live,
        usage.peak,
        usage.live - linear,
        usage.requests,
        usage.deallocs,
        first.since(registered),
        warm.since(first),
        fault.since(warm),
    );
}

#[derive(Debug, Copy, Clone)]
enum Stack {
    Default,
    Fixed(usize),
}

fn engine(stack: Stack) -> Engine {
    let mut cfg = Config::default();
    cfg.compilation_mode(CompilationMode::Eager)
        .consume_fuel(true)
        .allow_start_fn(false)
        .wasm_multi_memory(false)
        .wasm_custom_page_sizes(true)
        .wasm_simd(true)
        .wasm_relaxed_simd(false)
        .wasm_multi_value(true)
        .set_max_recursion_depth(64)
        .set_max_cached_stacks(1);
    if let Stack::Fixed(bytes) = stack {
        cfg.set_min_stack_height(bytes).set_max_stack_height(bytes);
    }
    Engine::new(&cfg)
}

// No memory, start function or imports. The global counts actual frame entries,
// including the initial call. A post-call add prevents tail recursion.
fn depth_fixture(locals: u8) -> Vec<u8> {
    assert!(locals < 128);
    let mut wasm = b"\0asm\x01\0\0\0".to_vec();
    section(&mut wasm, 1, &[1, 0x60, 1, 0x7f, 1, 0x7f]);
    section(&mut wasm, 3, &[1, 0]);
    section(&mut wasm, 6, &[1, 0x7f, 1, 0x41, 0, 0x0b]);
    section(&mut wasm, 7, b"\x02\x04deep\x00\x00\x07entered\x03\x00");
    let mut code = vec![
        1, 0, 1, locals, 0x7e, // function body with i64 locals
        0x23, 0, 0x41, 1, 0x6a, 0x24, 0, // entered += 1
        0x20, 0, 0x41, 1, 0x4b, 0x04, 0x7f, // if n > 1
        0x20, 0, 0x41, 1, 0x6b, 0x10, 0, 0x41, 1, 0x6a, // deep(n - 1) + 1
        0x05, 0x41, 1, 0x0b, 0x0b, // else 1
    ];
    code[1] = (code.len() - 2) as u8;
    section(&mut wasm, 10, &code);
    wasm
}

struct DepthProbe {
    store: Store<()>,
    deep: TypedFunc<i32, i32>,
    entered: Global,
}

impl DepthProbe {
    fn new(engine: &Engine, bytes: &[u8]) -> Self {
        let mut store = Store::new(engine, ());
        let module = Module::new(engine, bytes).unwrap();
        let instance = Linker::new(engine)
            .instantiate_and_start(&mut store, &module)
            .unwrap();
        let entered = instance.get_global(&store, "entered").unwrap();
        let deep = instance.get_typed_func(&store, "deep").unwrap();
        Self {
            store,
            deep,
            entered,
        }
    }

    // Bounded registration-only fuel. Measure actual entries even on a trap.
    fn check(&mut self, requested: i32, budget: u64, expected: Option<TrapCode>) -> (i32, u64) {
        self.entered.set(&mut self.store, Val::I32(0)).unwrap();
        self.store.set_fuel(budget).unwrap();
        let result = self.deep.call(&mut self.store, requested);
        let entered = self.entered.get(&self.store).i32().unwrap();
        if let Some(trap) = expected {
            assert_eq!(result.unwrap_err().as_trap_code(), Some(trap));
        } else {
            assert_eq!(result.unwrap(), requested);
            assert_eq!(entered, requested);
        }
        (entered, budget - self.store.get_fuel().unwrap())
    }
}

// Drops all probe handles and the separate store before guest registration.
// The engine and its stack cache survive, including any retained engine metadata.
fn prewarm(engine: &Engine, bytes: &[u8]) -> [(i32, u64); 3] {
    let mut probe = DepthProbe::new(engine, bytes);
    let ok = probe.check(64, REGISTRATION_FUEL, None);
    let before = meter::sample();
    let overflow = probe.check(65, REGISTRATION_FUEL, Some(TrapCode::StackOverflow));
    assert_eq!(overflow.0, 64);
    // Unlike an entry-block fuel failure this exercises a partially run guest.
    let partial = probe.check(64, FUEL, Some(TrapCode::OutOfFuel));
    assert!(partial.0 > 0 && partial.0 < 64 && partial.1 > 0);
    assert_eq!(probe.check(64, REGISTRATION_FUEL, None), ok);
    assert_eq!(meter::sample(), before);
    [ok, overflow, partial]
}

// Negative control on a fresh engine, outside roster measurement. A fixed
// call-frame limit alone does not prevent growth as frame width increases.
fn wider_frames(stack: Stack) {
    let engine = engine(stack);
    prewarm(&engine, &depth_fixture(WARM_LOCALS));
    for locals in [40, 68] {
        let mut probe = DepthProbe::new(&engine, &depth_fixture(locals));
        let overflow = match stack {
            Stack::Default => false,
            Stack::Fixed(bytes) => usize::from(locals) * 8 * 64 > bytes,
        };
        let before = meter::begin();
        let trap = overflow.then_some(TrapCode::StackOverflow);
        let outcome = probe.check(64, REGISTRATION_FUEL, trap);
        let after = meter::sample();
        let growth = after.since(before);
        match stack {
            Stack::Default => assert!(growth.requests > 0 && growth.live > 0),
            Stack::Fixed(_) => assert_eq!(before, after),
        }
        assert_eq!(probe.check(64, REGISTRATION_FUEL, trap), outcome);
        assert_eq!(meter::sample(), after);
        println!(
            "control stack={stack:?} locals={locals} check={outcome:?} overflow={overflow} growth={growth:?}"
        );
    }
}

fn main() {
    println!("Depth checks report (entered, fuel spent) for 64, 65, and 64 with {FUEL} fuel.");
    println!("Warm steps per case and per fault budget: {STEPS}");
    for stack in [
        Stack::Default,
        Stack::Fixed(16 * 1024),
        Stack::Fixed(32 * 1024),
    ] {
        run(12288, 8, stack, false);
        wider_frames(stack);
        run(12288, 8, stack, true);
        run(32768, 8, stack, true);
        run(65536, 6, stack, true);
        // Interpreter-only over-cap control. M7 MC must reject this roster.
        run(65536, 8, stack, true);
    }
}
