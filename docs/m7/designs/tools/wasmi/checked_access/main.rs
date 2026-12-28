//! Laboratory for the checked accesses, the code size and the trial load of D32. See README.md.
//! `main` runs everything that needs no C compiler, `main guests DIR` runs the C guests in every form, and
//! `main rosters` reads lines "name TAB file,file" and measures each roster.
mod lower;
mod meter;
mod trial;
use lower::{Form, leb, lower, sleb};
use wasmi::{Caller, CompilationMode, Config, Engine, Error, Linker, Memory, Module, Store, TrapCode, TypedFunc};

const FORMS: [Form; 5] = [Form::Stock, Form::HostCall, Form::Bias, Form::BiasMark, Form::Range];
const HOST: &str = "SAPPHIRE_MOD_HOST";
const BARRIER: &str = "sapphire_barrier";

fn config() -> Config {
    let mut cfg = Config::default();
    cfg.compilation_mode(CompilationMode::Eager).consume_fuel(true).allow_start_fn(false).wasm_multi_memory(false)
        .wasm_custom_page_sizes(true).wasm_simd(true).wasm_relaxed_simd(false).wasm_multi_value(true)
        .set_max_recursion_depth(64).set_max_cached_stacks(1).set_min_stack_height(32768).set_max_stack_height(32768);
    cfg
}
struct Host { memory: Option<Memory>, view: Vec<u8>, lines: Vec<bool>, emitted: usize }
fn host(size: usize) -> Host { Host { memory: None, view: vec![0; 4096], lines: vec![false; size / 64 + 1], emitted: 0 } }
fn section(m: &mut Vec<u8>, id: u8, b: &[u8]) { m.push(id); leb(m, b.len() as u64); m.extend(b); }
fn module(sections: &[(u8, Vec<u8>)]) -> Vec<u8> { let mut m = b"\0asm\x01\0\0\0".to_vec(); for (id, b) in sections { section(&mut m, *id, b); } m }

/// One function (i32 base, i64 value) with a 64 KiB memory. `unit` appends one unit of code.
fn example(count: usize, unit: &dyn Fn(&mut Vec<u8>, usize)) -> Vec<u8> {
    let mut m = b"\0asm\x01\0\0\0".to_vec();
    section(&mut m, 1, &[1, 0x60, 2, 0x7f, 0x7e, 0]);
    section(&mut m, 3, &[1, 0]);
    section(&mut m, 5, &[1, 1, 1, 1]);
    section(&mut m, 7, b"\x02\x06memory\x02\x00\x01f\x00\x00");
    let mut code = vec![1, 2, 0x7f];
    for k in 0..count { unit(&mut code, k); }
    code.push(0x0b);
    let mut body = vec![1];
    leb(&mut body, code.len() as u64);
    body.extend(code);
    section(&mut m, 10, &body);
    m
}
fn linker(engine: &Engine) -> Linker<Host> {
    let mut l = Linker::new(engine);
    l.func_wrap(BARRIER, "load", |c: Caller<'_, Host>, a: i32, o: i32, n: i32| -> Result<(), Error> {
        let at = u64::from(a as u32) + u64::from(o as u32);
        let size = c.data().lines.len() as u64 * 64 - 64;
        if at < 0x1000 || at + n as u64 > size { return Err(TrapCode::MemoryOutOfBounds.into()); }
        Ok(())
    }).unwrap();
    l.func_wrap(BARRIER, "store", |mut c: Caller<'_, Host>, a: i32, o: i32, n: i32| -> Result<(), Error> {
        let at = u64::from(a as u32) + u64::from(o as u32);
        let size = c.data().lines.len() as u64 * 64 - 64;
        if at < 0x1080 || at + n as u64 > size { return Err(TrapCode::MemoryOutOfBounds.into()); }
        let lines = &mut c.data_mut().lines;
        lines[at as usize / 64] = true;
        lines[(at as usize + n as usize - 1) / 64] = true;
        Ok(())
    }).unwrap();
    l.func_wrap(BARRIER, "range", |mut c: Caller<'_, Host>, a: i32, o: i32, n: i32| -> Result<(), Error> {
        let (at, n) = (a as u32 as usize + o as u32 as usize, n as u32 as usize);
        let size = c.data().lines.len() * 64 - 64;
        if n != 0 && at < 0x1080 || at + n > size { return Err(TrapCode::MemoryOutOfBounds.into()); }
        if n > 0 { for l in at / 64..=(at + n - 1) / 64 { c.data_mut().lines[l] = true; } }
        Ok(())
    }).unwrap();
    // The same rule for a range, then the copy itself: what a bulk import would do
    l.func_wrap(BARRIER, "copy", |mut c: Caller<'_, Host>, d: i32, s: i32, n: i32| -> Result<(), Error> {
        let (d, s, n) = (d as u32 as usize, s as u32 as usize, n as u32 as usize);
        let size = c.data().lines.len() * 64 - 64;
        if n != 0 && (d < 0x1080 || s < 0x1000) || d + n > size || s + n > size { return Err(TrapCode::MemoryOutOfBounds.into()); }
        let memory = c.data().memory.unwrap();
        memory.data_mut(&mut c).copy_within(s..s + n, d);
        if n > 0 { for l in d / 64..=(d + n - 1) / 64 { c.data_mut().lines[l] = true; } }
        Ok(())
    }).unwrap();
    l.func_wrap(HOST, "abi_read_view", |mut c: Caller<'_, Host>, req: i32, len: i32, out: i32| -> Result<(), Error> {
        let memory = c.data().memory.unwrap();
        assert_eq!(len, 8);
        let (mem, h) = memory.data_and_store_mut(&mut c);
        let word = |i: usize| u32::from_le_bytes(mem[i..i + 4].try_into().unwrap()) as usize;
        let (from, n) = (word(req as usize), word(req as usize + 4));
        mem[out as usize..out as usize + n].copy_from_slice(&h.view[from..from + n]);
        if n > 0 { for l in out as usize / 64..=(out as usize + n - 1) / 64 { h.lines[l] = true; } }
        Ok(())
    }).unwrap();
    l.func_wrap(HOST, "abi_emit_batch", |mut c: Caller<'_, Host>, _p: i32, n: i32| -> i32 { c.data_mut().emitted += n as usize; n }).unwrap();
    l
}

/// Kept bytes of the second copy of a module: the engine's reusable translation buffers already have their size.
fn kept(bytes: &[u8]) -> i64 {
    let engine = Engine::new(&config());
    let first = Module::new(&engine, bytes).unwrap();
    let before = meter::begin();
    let second = Module::new(&engine, bytes).unwrap();
    let used = meter::now().since(before).live;
    drop((first, second));
    used
}
fn fuel(bytes: &[u8]) -> u64 {
    let engine = Engine::new(&config());
    let module = Module::new(&engine, bytes).unwrap();
    let mut store = Store::new(&engine, host(65536));
    let i = linker(&engine).instantiate_and_start(&mut store, &module).unwrap();
    store.data_mut().memory = i.get_memory(&store, "memory");
    let f: TypedFunc<(i32, i64), ()> = i.get_typed_func(&store, "f").unwrap();
    store.set_fuel(100_000_000).unwrap();
    f.call(&mut store, (0x4000, 0x0101)).unwrap();
    100_000_000 - store.get_fuel().unwrap()
}

/// Per unit: fuel, kept bytes and Wasm bytes, from the difference of 400 and 200 units.
fn per_unit(name: &str, unit: &dyn Fn(&mut Vec<u8>, usize), forms: &[Form]) {
    for form in forms {
        let make = |n| lower(&example(n, unit), *form).0;
        let (a, b) = (make(200), make(400));
        let d = |x: i64, y: i64| (y - x) as f64 / 200.0;
        println!("{name:34} {:9} fuel {:6.2}  kept {:7.2} B  wasm {:6.2} B", format!("{form:?}"),
                 d(fuel(&a) as i64, fuel(&b) as i64), d(kept(&a), kept(&b)), d(a.len() as i64, b.len() as i64));
    }
}
fn store32(o: &mut Vec<u8>, off: u64) { o.extend([0x36, 2]); leb(o, off); }
fn store64(o: &mut Vec<u8>, off: u64) { o.extend([0x37, 3]); leb(o, off); }

fn smallest() {
    // base = p + 256 k, a new base local for each unit; the first line gives the price of that alone
    let base = |o: &mut Vec<u8>, k: usize| { o.extend([0x20, 0, 0x41]); sleb(o, (k as i64 % 64) * 256 + 4); o.extend([0x6a, 0x21, 2]); };
    per_unit("base only", &|o, k| base(o, k), &[Form::Stock]);
    per_unit("base, 1 x i32.store", &|o, k| { base(o, k); o.extend([0x20, 2, 0x20, 3]); store32(o, 8); }, &FORMS);
    per_unit("base, 3 x i64.store (24 B command)", &|o, k| { base(o, k); for j in 0..3 { o.extend([0x20, 2, 0x20, 1]); store64(o, j * 8); } }, &FORMS);
    per_unit("base, 4 x i32.store (16 B)", &|o, k| { base(o, k); for j in 0..4 { o.extend([0x20, 2, 0x20, 3]); store32(o, j * 4); } }, &FORMS);
    per_unit("base, 8 x i64.store (64 B)", &|o, k| { base(o, k); for j in 0..8 { o.extend([0x20, 2, 0x20, 1]); store64(o, j * 8); } }, &FORMS);
    per_unit("base, 1 x i32.load", &|o, k| { base(o, k); o.extend([0x20, 2, 0x28, 2, 8, 0x21, 3]); }, &FORMS);
    per_unit("base, 4 x i32.load", &|o, k| { base(o, k); for j in 0..4u8 { o.extend([0x20, 2, 0x28, 2, j * 4, 0x21, 3]); } }, &FORMS);
    per_unit("constant address, 1 x i32.store", &|o, k| { o.push(0x41); sleb(o, 0x4000 + (k as i64 % 64) * 64); o.extend([0x20, 3]); store32(o, 0); }, &[Form::Stock, Form::Range]);
    // a mask costs what the bias costs, but it turns a wrong address into a wrong write
    per_unit("base, mask, 1 x i32.store", &|o, k| { base(o, k); o.extend([0x20, 2, 0x41, 0xff, 0xff, 3, 0x71, 0x20, 3]); store32(o, 0x1080); }, &[Form::Stock]);
    // a constant 24 B command: three constant addresses
    per_unit("constant address, 3 x i64.store", &|o, k| { for j in 0..3 { o.push(0x41); sleb(o, 0x1480 + (k as i64 % 32) * 24 + j * 8); o.extend([0x20, 1]); store64(o, 0); } }, &[Form::Stock, Form::Range, Form::HostCall]);
    per_unit("array i, 1 x i32.store offset 0x4000", &|o, k| { base(o, k); o.extend([0x20, 2, 0x20, 3]); store32(o, 0x4000); }, &FORMS);
}

/// Copy of `len` bytes: checked i64 stores, memory.copy with one check, or one host call for everything.
fn bulk() {
    for len in [24u64, 64, 256, 1024] {
        let words = |o: &mut Vec<u8>, _k: usize| { for j in 0..len / 8 { o.extend([0x20, 0]); o.extend([0x20, 0, 0x29, 3]); leb(o, 0x1000 + j * 8); store64(o, j * 8); } };
        per_unit(&format!("copy {len} B with i64 words"), &words, &[Form::Stock, Form::HostCall, Form::Range]);
        for (name, call) in [("memory.copy", 0), ("store check, memory.copy", 1), ("one host call", 2)] {
            let build = |n: usize| {
                let mut m = b"\0asm\x01\0\0\0".to_vec();
                section(&mut m, 1, &[2, 0x60, 2, 0x7f, 0x7e, 0, 0x60, 3, 0x7f, 0x7f, 0x7f, 0]);
                let mut im = vec![2];
                for f in ["store", "copy"] { im.push(16); im.extend(BARRIER.as_bytes()); im.push(f.len() as u8); im.extend(f.as_bytes()); im.extend([0, 1]); }
                section(&mut m, 2, &im);
                section(&mut m, 3, &[1, 0]);
                section(&mut m, 5, &[1, 1, 1, 1]);
                section(&mut m, 7, b"\x02\x06memory\x02\x00\x01f\x00\x02");
                let mut code = vec![1, 2, 0x7f];
                let n32 = |o: &mut Vec<u8>, x: u64| { o.push(0x41); sleb(o, x as i64); };
                for _ in 0..n {
                    if call == 1 { code.extend([0x20, 0]); n32(&mut code, 0); n32(&mut code, len); code.extend([0x10, 0]); }
                    code.extend([0x20, 0]);
                    code.extend([0x20, 0]); n32(&mut code, 0x1000); code.push(0x6a);
                    n32(&mut code, len);
                    if call == 2 { code.extend([0x10, 1]); } else { code.extend([0xfc, 10, 0, 0]); }
                }
                code.push(0x0b);
                let mut body = vec![1]; leb(&mut body, code.len() as u64); body.extend(code);
                section(&mut m, 10, &body);
                m
            };
            let (a, b) = (build(200), build(400));
            let d = |x: i64, y: i64| (y - x) as f64 / 200.0;
            println!("{:34} {:9} fuel {:6.2}  kept {:7.2} B  wasm {:6.2} B", format!("copy {len} B: {name}"), "", d(fuel(&a) as i64, fuel(&b) as i64), d(kept(&a), kept(&b)), d(a.len() as i64, b.len() as i64));
        }
    }
}

struct Live { store: Store<Host>, memory: Memory, call: TypedFunc<(i32, i32), i32> }
fn open(engine: &Engine, link: &Linker<Host>, module: &Module) -> Live {
    let mut store = Store::new(engine, host(65536));
    let i = link.instantiate_and_start(&mut store, module).unwrap();
    let memory = i.get_memory(&store, "memory").unwrap();
    store.data_mut().memory = Some(memory);
    let call = i.get_typed_func(&store, "sapphire_tick_batch").unwrap();
    Live { store, memory, call }
}

/// Runs each C guest in every form on the same 600 steps and compares memory, result and marked lines.
fn guests(dir: &str) {
    let mut rng = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = move || { rng ^= rng >> 12; rng ^= rng << 25; rng ^= rng >> 27; rng.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 32 };
    for level in ["Oz", "O2"] { for name in ["pulse", "price", "quest", "director", "flood"] {
        let source = std::fs::read(format!("{dir}/{name}-{level}.wasm")).unwrap();
        let steps: Vec<(i32, Vec<u8>)> = (0..600).map(|_| {
            let mut v = vec![0u8; 4096];
            for w in v.chunks_mut(4) { w.copy_from_slice(&((next() % 40) as u32).to_le_bytes()); }
            for e in 0..16 { let at = 192 + e * 32; v[at] = (next() % 8) as u8; v[at + 1] = 0; }
            ((next() % 5) as i32, v)
        }).collect();
        let mut truth: Vec<(i32, Vec<u8>, usize)> = Vec::new();
        for form in FORMS {
            let (bytes, stats) = lower(&source, form);
            let engine = Engine::new(&config());
            let link = linker(&engine);
            let module = Module::new(&engine, &bytes[..]).unwrap();
            let mut g = open(&engine, &link, &module);
            let fresh = g.memory.data(&g.store).to_vec();
            let (mut most, mut sum, mut marked) = (0, 0, 0);
            for (k, (n, view)) in steps.iter().enumerate() {
                g.store.data_mut().view.copy_from_slice(view);
                g.store.data_mut().lines.fill(false);
                { let m = g.memory.data_mut(&mut g.store); m[..0x1000].fill(0); m[0x1000..0x1008].copy_from_slice(&(k as u64).to_le_bytes()); m[0x1024..0x1028].copy_from_slice(&(k as u32 * 7).to_le_bytes()); m[0x1020..0x1024].copy_from_slice(&(k as u32 * 7).to_le_bytes()); }
                let before = g.memory.data(&g.store).to_vec();
                g.store.set_fuel(10_000_000).unwrap();
                let r = g.call.call(&mut g.store, (*n, k as i32 * 7)).unwrap();
                let used = 10_000_000 - g.store.get_fuel().unwrap();
                most = most.max(used); sum += used;
                let mem = g.memory.data(&g.store).to_vec();
                if form == Form::Stock { truth.push((r, mem.clone(), 0)); }
                else { assert!(truth[k].0 == r && truth[k].1[0x1000..] == mem[0x1000..], "{name} {form:?} step {k}"); }
                if matches!(form, Form::BiasMark | Form::Range | Form::HostCall) {
                    let h = g.store.data();
                    let fixed = fixed_lines(&source);
                    for l in 0x1080 / 64..1024 { let hit = mem[l] != 0 || h.lines[l]; marked += usize::from(hit);
                        if before[l * 64..l * 64 + 64] != mem[l * 64..l * 64 + 64] { assert!(hit || fixed[l], "{name} {form:?} step {k} line {l} changed without a mark"); } }
                }
                // warm reset: everything but the board comes back
                let m = g.memory.data_mut(&mut g.store);
                m[0x1180..].copy_from_slice(&fresh[0x1180..]);
                if form == Form::Stock { truth[k].1 = mem; }
            }
            let code = lower::code_len(&bytes);
            let k = kept(&bytes);
            println!("{name:8} {level} {:9} wasm code {:5} B (author {:4})  kept {:6} B = {:5.2} x author  fuel mean {:7.1} max {:6}  lines {:5.1}  {:?}", format!("{form:?}"), code, stats.code, k, k as f64 / stats.code as f64, sum as f64 / 600.0, most, marked as f64 / 600.0, (stats.loads, stats.stores, stats.fixed, stats.checks, stats.marks, stats.calls));
        }
    } }
}
/// Lines that a store with a constant address can touch.
fn fixed_lines(source: &[u8]) -> Vec<bool> {
    use wasmparser::{Operator::*, Parser, Payload};
    let mut out = vec![false; 1025];
    for p in Parser::new(0).parse_all(source) { if let Payload::CodeSectionEntry(b) = p.unwrap() {
        let mut stack_const = Vec::new();
        for op in b.get_operators_reader().unwrap() { let op = op.unwrap();
            if let I32Const { value } = op { stack_const.push(value as u32); }
            // over-approximation: every constant in this function plus this offset
            let (m, w) = match op { I32Store { memarg } => (memarg, 4), I64Store { memarg } => (memarg, 8), I32Store8 { memarg } => (memarg, 1), I32Store16 { memarg } => (memarg, 2), _ => continue };
            if m.offset >= 0x1080 && stack_const.contains(&0) { for a in m.offset..m.offset + w { out[a as usize / 64] = true; } }
        } } }
    out
}

/// Addresses at every edge: each form must trap exactly where the rule says.
fn edges() {
    let mut n = 0;
    for form in [Form::HostCall, Form::Bias, Form::BiasMark, Form::Range] {
        for store in [false, true] { for off in [0u64, 4, 0x7c, 0x0ffc, 0x1000, 0x107c, 0x1080, 0x4000] { for wide in [false, true] {
            let unit = |o: &mut Vec<u8>, _k: usize| {
                if store { o.extend([0x20, 0, 0x20, 1]); if wide { store64(o, off) } else { o.pop(); o.push(3); store32(o, off) } }
                else { o.extend([0x20, 0]); if wide { o.extend([0x29, 3]); leb(o, off); o.extend([0x1a]); } else { o.extend([0x28, 2]); leb(o, off); o.extend([0x21, 3]); } }
            };
            let bytes = lower(&example(1, &unit), form).0;
            let engine = Engine::new(&config());
            let module = Module::new(&engine, &bytes[..]).unwrap();
            let mut s = Store::new(&engine, host(65536));
            let i = linker(&engine).instantiate_and_start(&mut s, &module).unwrap();
            let memory = i.get_memory(&s, "memory").unwrap();
            s.data_mut().memory = Some(memory);
            let f: TypedFunc<(i32, i64), ()> = i.get_typed_func(&s, "f").unwrap();
            let w = if wide { 8u64 } else { 4 };
            let floor = if store { 0x1080u64 } else { 0x1000 };
            for edge in [0i64, 0x1000 - off as i64, 0x1080 - off as i64, 0x4000, 65536 - off as i64, 1 << 31, (1 << 32) - off as i64, 1 << 32] { for d in -10i64..=10 {
                let a = (edge + d) as u32;
                let at = u64::from(a) + off;
                s.set_fuel(1000).unwrap();
                s.data_mut().lines.fill(false);
                memory.data_mut(&mut s).fill(0);
                let r = f.call(&mut s, (a as i32, -1));
                let ok = at >= floor && at + w <= 65536;
                assert_eq!(r.is_ok(), ok, "{form:?} store {store} offset {off:#x} width {w} base {a:#x}");
                if let Err(e) = r { assert_eq!(e.as_trap_code(), Some(TrapCode::MemoryOutOfBounds)); }
                else if store && form != Form::Bias { for l in at / 64..=(at + w - 1) / 64 { assert!(memory.data(&s)[l as usize] != 0 || s.data().lines[l as usize]); } }
                // nothing below 0x1080 but the marks may change
                if form != Form::Bias { assert!(memory.data(&s)[0x1000..0x1080].iter().all(|b| *b == 0)); }
                n += 1;
            } }
        } } }
    }
    println!("edges: {n} accesses trap or pass exactly as the rule says");
}

/// One function that calls itself `n` deep with 24 i64 locals.
fn depth_probe() -> Vec<u8> {
    let mut w = b"\0asm\x01\0\0\0".to_vec();
    section(&mut w, 1, &[1, 0x60, 1, 0x7f, 1, 0x7f]);
    section(&mut w, 3, &[1, 0]);
    section(&mut w, 7, b"\x01\x04deep\x00\x00");
    let code = [1, 24, 0x7e, 0x20, 0, 0x41, 1, 0x4b, 0x04, 0x7f, 0x20, 0, 0x41, 1, 0x6b, 0x10, 0, 0x41, 1, 0x6a, 0x05, 0x41, 1, 0x0b, 0x0b];
    let mut c = vec![1, code.len() as u8]; c.extend(code);
    section(&mut w, 10, &c);
    w
}

/// Imports of a guest, without an effect.
fn imports(link: &mut Linker<()>) {
    link.func_wrap(HOST, "abi_read_view", |_: i32, _: i32, _: i32| {}).unwrap();
    link.func_wrap(HOST, "abi_emit_batch", |_: i32, _: i32| -> i32 { 0 }).unwrap();
    for f in ["load", "store"] { link.func_wrap(BARRIER, f, |_: i32, _: i32, _: i32| {}).unwrap(); }
}

/// The same guest with a memory of 40,960 B, so that eight of them fill the 320 KiB of guest memory.
fn eighth(bytes: Vec<u8>) -> Vec<u8> {
    use wasmparser::{Parser, Payload};
    let at = Parser::new(0).parse_all(&bytes).find_map(|p| match p.unwrap() { Payload::MemorySection(r) => Some(r.range()), _ => None }).unwrap();
    assert!(at.len() < 128);
    let mut out = bytes[..at.start - 1].to_vec();
    out.extend([9, 1, 9, 0x80, 0xc0, 2, 0x80, 0xc0, 2, 0]);
    out.extend(&bytes[at.end..]);
    out
}

/// One roster of guest files. The last column is the answer of the trial load.
fn roster(name: &str, files: &str, forms: &[Form]) {
    for form in forms {
        let (guests, stats): (Vec<_>, Vec<_>) = files.split(',').map(|n| { let (g, s) = lower(&source(n), *form); (eighth(g), s) }).unzip();
        let shape = trial::Shape::of(&guests);
        let t = trial::load(&guests, false).unwrap();
        println!("{name} | {form:?} guests {} functions {} author {} lowered {} largest {} other {} data {} | kept {} rounded {} peak {} temporary {} | {}", guests.len(), shape.functions,
            stats.iter().map(|s| s.code).sum::<usize>(), shape.code, shape.largest, shape.other, shape.data, t.kept, t.rounded, t.peak, t.temporary, trial::verdict(&guests));
    }
}

/// Kept and peak bytes of a hand-made module after its module handle is dropped, without linear memory.
fn odd(name: &str, bytes: &[u8]) {
    meter::linear_sizes(&[65536]);
    let t0 = meter::begin();
    let engine = Engine::new(&config());
    let mut store = Store::new(&engine, ());
    let module = Module::new(&engine, bytes).unwrap();
    let held = meter::now().since(t0).live;
    Linker::new(&engine).instantiate_and_start(&mut store, &module).unwrap();
    let with = meter::now().since(t0).live;
    drop(module);
    let e = meter::now().since(t0);
    println!("{name:44} code {:6} | module {held:8} with instance {with:8} after Module drop {:8} peak {:8} | per code byte {:6.2}", lower::code_len(bytes), e.live, e.peak, e.peak as f64 / lower::code_len(bytes) as f64);
}
fn hostile() {
    let n = 16_000usize;
    let run = |name: &str, unit: &[u8], close: &[u8], open: &[u8]| {
        let k = (n - open.len() - close.len()) / unit.len();
        let bytes = example(1, &|o, _| { o.extend(open); for _ in 0..k { o.extend(unit); } o.extend(close); });
        odd(name, &bytes);
    };
    run("i32.eqz chain", &[0x45], &[0x21, 2], &[0x20, 0]);
    run("i32.const 1, i32.add", &[0x41, 1, 0x6a], &[0x21, 2], &[0x20, 0]);
    run("local.get, i32.add", &[0x20, 0, 0x6a], &[0x21, 2], &[0x20, 0]);
    run("local.get, local.set", &[0x20, 0, 0x21, 2], &[], &[]);
    run("i64.const, local.set", &[0x42, 1, 0x21, 1], &[], &[]);
    run("empty block", &[0x02, 0x40, 0x0b], &[], &[]);
    run("empty loop", &[0x03, 0x40, 0x0b], &[], &[]);
    run("block with br_if", &[0x02, 0x40, 0x20, 0, 0x0d, 0, 0x0b], &[], &[]);
    run("if else", &[0x20, 0, 0x04, 0x40, 0x05, 0x0b], &[], &[]);
    run("i32.popcnt chain", &[0x69], &[0x21, 2], &[0x20, 0]);
    run("global-free load chain", &[0x28, 2, 0], &[0x21, 2], &[0x20, 0]);
    run("memory.size, drop", &[0x3f, 0, 0x1a], &[], &[]);
    run("v128 splat, extract", &[0xfd, 17, 0xfd, 27, 0], &[0x21, 2], &[0x20, 0]);
    // nested blocks: 200 deep, many times
    let mut deep = Vec::new(); for _ in 0..200 { deep.extend([0x02, 0x40]); } for _ in 0..200 { deep.push(0x0b); }
    run("200 nested blocks", &deep, &[], &[]);
    let mut deep = Vec::new(); for _ in 0..200 { deep.extend([0x03, 0x40]); } for _ in 0..200 { deep.push(0x0b); }
    run("200 nested loops", &deep, &[], &[]);
    // br_table with many targets
    let mut t = vec![0x02, 0x40, 0x20, 0, 0x0e]; leb(&mut t, 1000); t.extend(vec![0u8; 1001]); t.push(0x0b);
    run("br_table of 1,000 targets", &t, &[], &[]);
    // many pushed locals, then one local.set that must preserve them
    let mut p = Vec::new(); for _ in 0..100 { p.extend([0x20, 2]); } p.extend([0x41, 1, 0x21, 2]); for _ in 0..100 { p.push(0x1a); }
    run("100 pushed locals preserved by local.set", &p, &[], &[]);
    // data segments: active and passive bytes, and functions without code
    for data in [0usize, 4096, 16384] { for passive in [false, true] {
        let mut m = b"\0asm\x01\0\0\0".to_vec();
        section(&mut m, 1, &[1, 0x60, 0, 0]); section(&mut m, 3, &[1, 0]); section(&mut m, 5, &[1, 1, 1, 1]); section(&mut m, 7, b"\x01\x06memory\x02\x00");
        section(&mut m, 10, &[1, 2, 0, 0x0b]);
        let mut d = vec![1]; if passive { d.push(1); } else { d.extend([0, 0x41]); sleb(&mut d, 0x3000); d.push(0x0b); }
        leb(&mut d, data as u64); d.extend(vec![7u8; data]); section(&mut m, 11, &d);
        odd(&format!("{data} B of {} data", if passive { "passive" } else { "active" }), &m);
    } }
    for (funcs, types) in [(1usize, 1usize), (32, 1), (33, 1), (64, 1), (97, 1), (225, 1), (512, 1), (1024, 1), (4096, 1), (8000, 1), (1, 64)] {
        let mut m = b"\0asm\x01\0\0\0".to_vec();
        let mut t = Vec::new(); leb(&mut t, types as u64); for k in 0..types { t.push(0x60); leb(&mut t, (k % 100) as u64); t.extend(vec![0x7f; k % 100]); t.push(0); }
        section(&mut m, 1, &t);
        let mut f = Vec::new(); leb(&mut f, funcs as u64); f.extend(vec![0u8; funcs]); section(&mut m, 3, &f);
        section(&mut m, 5, &[1, 1, 1, 1]); section(&mut m, 7, b"\x01\x06memory\x02\x00");
        let mut c = Vec::new(); leb(&mut c, funcs as u64); for _ in 0..funcs { c.extend([2, 0, 0x0b]); } section(&mut m, 10, &c);
        odd(&format!("{funcs} empty functions, {types} types"), &m);
    }
}

/// A file, or `fn:K`: a guest of K functions with one load each.
fn source(name: &str) -> Vec<u8> {
    match name.strip_prefix("fn:") { Some(k) => one_load(k.parse().unwrap()), None => std::fs::read(name).unwrap() }
}
fn one_load(k: usize) -> Vec<u8> {
    let mut m = b"\0asm\x01\0\0\0".to_vec();
    section(&mut m, 1, &[1, 0x60, 2, 0x7f, 0x7f, 1, 0x7f]);
    let mut f = Vec::new(); leb(&mut f, k as u64); f.extend(vec![0u8; k]); section(&mut m, 3, &f);
    section(&mut m, 5, &[1, 1, 1, 1]);
    let mut e = b"\x02\x06memory\x02\x00\x13sapphire_tick_batch\x00".to_vec(); e.push(0); section(&mut m, 7, &e);
    let mut c = Vec::new(); leb(&mut c, k as u64); for _ in 0..k { c.extend([7, 0, 0x20, 0, 0x28, 2, 0, 0x0b]); } section(&mut m, 10, &c);
    m
}

/// `example` with a memory of `size` bytes (custom page size 1).
fn sized(size: usize, code: &[u8]) -> Vec<u8> {
    let mut m = b"\0asm\x01\0\0\0".to_vec();
    section(&mut m, 1, &[1, 0x60, 2, 0x7f, 0x7e, 0]);
    section(&mut m, 3, &[1, 0]);
    let mut t = vec![1, 9]; leb(&mut t, size as u64); leb(&mut t, size as u64); t.push(0); section(&mut m, 5, &t);
    section(&mut m, 7, b"\x02\x06memory\x02\x00\x01f\x00\x00");
    let mut c = vec![1, 2, 0x7f]; c.extend(code); c.push(0x0b);
    let mut b = vec![1]; leb(&mut b, c.len() as u64); b.extend(c); section(&mut m, 10, &b);
    m
}

/// Random groups in the Range form against the fold of D32: after each call every changed byte from 0x1480 up must
/// lie in a restored line, no restored line may leave the memory, and no mark may lie past the last line plus six.
fn fold() {
    let mut rng = 0x2545_f491_4f6c_dd1du64;
    let mut next = move |n: u64| { rng ^= rng >> 12; rng ^= rng << 25; rng ^= rng >> 27; (rng.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 20) % n };
    for (size, log2) in [(65536usize, 6u32), (20_001, 6), (4088 * 64, 6), (4088 * 64 + 1, 7), (320 * 1024, 7), (4 << 20, 11)] {
        lower::LINE.store(log2, std::sync::atomic::Ordering::Relaxed);
        let line = 1usize << log2;
        let count = size.div_ceil(line);
        let engine = Engine::new(&config());
        let (mut blocks, mut several, mut calls, mut traps, mut past, mut high, mut naive) = (0, 0, 0, 0, 0, 0, 0);
        for _ in 0..1500 {
            let around = [0u64, 0x1000, 0x2000][next(3) as usize];
            let wide = [16u64, 64, 448, 2000, 16 * line as u64][next(5) as usize];
            let mut code = Vec::new();
            let mut spans: Vec<(u64, u64)> = Vec::new();
            for _ in 0..1 + next(8) {
                let (w, off) = (next(4), around + next(wide));
                if next(4) == 0 { code.extend([0x20, 0, [0x2d, 0x2f, 0x28, 0x29][w as usize], 0]); leb(&mut code, off); code.push(0x1a); }
                else { code.extend([0x20, 0, 0x20, 1]); if w < 3 { code.push(0xa7); } code.extend([[0x3a, 0x3b, 0x36, 0x37][w as usize], 0]); leb(&mut code, off); spans.push((off, off + (1 << w))); }
            }
            let (bytes, stats) = lower(&sized(size, &code), Form::Range);
            blocks += 1; several += usize::from(stats.marks > 1);
            let module = Module::new(&engine, &bytes[..]).unwrap();
            let mut s = Store::new(&engine, ());
            let i = Linker::new(&engine).instantiate_and_start(&mut s, &module).unwrap();
            let memory = i.get_memory(&s, "memory").unwrap();
            let f: TypedFunc<(i32, i64), ()> = i.get_typed_func(&s, "f").unwrap();
            for _ in 0..40 {
                let last = spans.iter().map(|x| x.1).max().unwrap_or(around + 8);
                let at = match next(4) { 0 => next(size as u64) as i64, 1 => 0x1480 - around as i64 + next(200) as i64 - 100, 2 => size as i64 - last as i64 - next(80) as i64 + 8, _ => size as i64 - last as i64 };
                memory.data_mut(&mut s).fill(0);
                s.set_fuel(10_000).unwrap();
                let ok = f.call(&mut s, (at as i32, -1)).is_ok();
                calls += 1; traps += usize::from(!ok);
                let mem = memory.data(&s);
                let mut kept = vec![false; size];
                let mut over = false;
                for (k, m) in mem[..0x1000].iter().enumerate() { if *m != 0 {
                    high = high.max(k + 1); over |= k >= count;
                    assert!(k < count + 7, "a mark past the end of the table");
                    let (a, b) = ((k * line).max(0x1480), (k * line + line).min(size));
                    if a < b { kept[a..b].fill(true); }
                } }
                past += usize::from(over);
                naive += usize::from(ok && over);
                for (k, m) in mem.iter().enumerate().skip(0x1000) { if *m != 0 { assert!(k >= 0x1080, "a write to the header"); assert!(k < 0x1480 || kept[k], "size {size} byte {k:#x} changed without a mark"); } }
            }
        }
        println!("memory {size:7} B line {line:4} B count {count:4}: {blocks} blocks, {several} with more than one mark; {calls} calls, {traps} trapped, {past} with a mark at or past the count ({naive} of them legal); highest table byte used {high} of {}", count + 7);
    }
    lower::LINE.store(6, std::sync::atomic::Ordering::Relaxed);
    // the last word of a 64 KiB guest
    let mut code = vec![0x20, 0, 0x20, 1, 0xa7]; store32(&mut code, 0);
    let engine = Engine::new(&config());
    let module = Module::new(&engine, &lower(&sized(65536, &code), Form::Range).0[..]).unwrap();
    let mut s = Store::new(&engine, ());
    let i = Linker::new(&engine).instantiate_and_start(&mut s, &module).unwrap();
    s.set_fuel(1000).unwrap();
    i.get_typed_func::<(i32, i64), ()>(&s, "f").unwrap().call(&mut s, (65532, -1)).unwrap();
    let marks: Vec<usize> = i.get_memory(&s, "memory").unwrap().data(&s)[..0x1000].iter().enumerate().filter(|x| *x.1 != 0).map(|x| x.0).collect();
    println!("one i32.store at 65,532 of 65,536 B marks lines {marks:?}");
}

/// memory.init behind a host call that checks and marks the destination. The instruction itself stays in the guest.
fn init() {
    let build = |n: usize, len: u64, checked: bool| {
        let mut m = b"\0asm\x01\0\0\0".to_vec();
        section(&mut m, 1, &[2, 0x60, 2, 0x7f, 0x7e, 0, 0x60, 3, 0x7f, 0x7f, 0x7f, 0]);
        let mut im = vec![1, 16]; im.extend(BARRIER.as_bytes()); im.extend([5]); im.extend(b"range"); im.extend([0, 1]); section(&mut m, 2, &im);
        section(&mut m, 3, &[1, 0]);
        section(&mut m, 5, &[1, 1, 1, 1]);
        section(&mut m, 7, b"\x02\x06memory\x02\x00\x01f\x00\x01");
        section(&mut m, 12, &[1]);
        let mut code = vec![1, 2, 0x7f];
        for _ in 0..n {
            if checked { code.extend([0x20, 0, 0x41, 0, 0x41]); sleb(&mut code, len as i64); code.extend([0x10, 0]); }
            code.extend([0x20, 0, 0x41, 0, 0x41]); sleb(&mut code, len as i64); code.extend([0xfc, 8, 0, 0]);
        }
        code.push(0x0b);
        let mut body = vec![1]; leb(&mut body, code.len() as u64); body.extend(code); section(&mut m, 10, &body);
        let mut d = vec![1, 1]; leb(&mut d, 1024); d.extend(vec![7u8; 1024]); section(&mut m, 11, &d);
        m
    };
    for len in [24u64, 64, 1024] { for checked in [false, true] {
        let (a, b) = (build(200, len, checked), build(400, len, checked));
        println!("memory.init {len:4} B {}: fuel {:.2} kept {:.2} B", if checked { "after a host check" } else { "alone             " },
            (fuel(&b) - fuel(&a)) as f64 / 200.0, (kept(&b) - kept(&a)) as f64 / 200.0);
    } }
    let engine = Engine::new(&config());
    let module = Module::new(&engine, &build(1, 100, true)[..]).unwrap();
    let mut s = Store::new(&engine, host(65536));
    let i = linker(&engine).instantiate_and_start(&mut s, &module).unwrap();
    drop(module);
    let memory = i.get_memory(&s, "memory").unwrap();
    let f: TypedFunc<(i32, i64), ()> = i.get_typed_func(&s, "f").unwrap();
    let mut n = 0;
    for edge in [0i64, 0x1080, 0x4000, 65536 - 100, 1 << 32] { for d in -70..=70 {
        let at = (edge + d) as u32 as usize;
        memory.data_mut(&mut s).fill(0); s.data_mut().lines.fill(false); s.set_fuel(1000).unwrap();
        let ok = f.call(&mut s, (at as i32, 0)).is_ok();
        assert_eq!(ok, at >= 0x1080 && at + 100 <= 65536);
        for (k, m) in memory.data(&s).iter().enumerate() { assert_eq!(*m == 7, ok && k >= at && k < at + 100); assert!(*m == 0 || s.data().lines[k / 64]); }
        n += 1;
    } }
    // A length of 0 touches no byte: the floors do not apply, and only an address past the end traps.
    s.data_mut().memory = Some(memory);
    let (mut im, mut ex) = (vec![2], vec![2]);
    for (k, name) in ["range", "copy"].iter().enumerate() {
        im.push(16); im.extend(BARRIER.as_bytes()); im.push(name.len() as u8); im.extend(name.as_bytes()); im.extend([0, 0]);
        ex.push(name.len() as u8); ex.extend(name.as_bytes()); ex.extend([0, k as u8]);
    }
    let hosts = Module::new(&engine, &self::module(&[(1, vec![1, 0x60, 3, 0x7f, 0x7f, 0x7f, 0]), (2, im), (7, ex)])[..]).unwrap();
    let i = linker(&engine).instantiate_and_start(&mut s, &hosts).unwrap();
    for name in ["range", "copy"] {
        let f: TypedFunc<(i32, i32, i32), ()> = i.get_typed_func(&s, name).unwrap();
        for (at, ok) in [(0, true), (0x107f, true), (65536, true), (65537, false)] {
            s.data_mut().lines.fill(false);
            assert_eq!(f.call(&mut s, (at, 0, 0)).is_ok(), ok, "{name}: 0 bytes at {at:#x}");
            assert!(s.data().lines.iter().all(|l| !l));
        }
    }
    println!("memory.init after a host check: {n} calls trap, write and mark exactly as the rule says, with the module handle dropped");
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => { smallest(); bulk(); init(); edges(); fold(); hostile(); one_load_rosters(); trial::run(); }
        ["trial"] => trial::run(),
        ["guests", dir] => guests(dir),
        ["rosters"] => for line in std::io::stdin().lines() {
            let line = line.unwrap();
            let (name, files) = line.split_once('\t').unwrap();
            roster(name, files, if name.starts_with("random") { &[Form::Range] } else { &[Form::Stock, Form::Range, Form::HostCall] });
        },
        _ => panic!("see the head of main.rs"),
    }
}
fn one_load_rosters() {
    for k in [32, 64, 128, 512, 1024] { roster(&format!("1 x fn:{k}"), &format!("fn:{k}"), &[Form::Range]); }
    for k in [4, 8, 16, 64] { roster(&format!("8 x fn:{k}"), &vec![format!("fn:{k}"); 8].join(","), &[Form::Range]); }
}
