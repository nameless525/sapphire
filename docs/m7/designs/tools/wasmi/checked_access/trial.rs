//! The trial load of D32: one roster, outside the arena, before a pack becomes active. Every byte that it requests is
//! counted. The loader can compare only between two calls of Wasmi, because a Rust allocator must not unwind, so the
//! limits of `Shape` have to keep one call small enough.
use crate::lower::leb;
use crate::{config, depth_probe, meter, module};
use wasmi::{Engine, Linker, Module, Store, TypedFunc};
use wasmparser::{BlockType, Encoding, FuncValidatorAllocations, Operator, Parser, Payload, ValidPayload, Validator, WasmFeatures};

/// Interpreter bytes in the arena: kept, and at the peak while loading.
pub const INTERPRETER: i64 = 106_496;
/// Temporary memory of one trial: interpreter, value stack, linear memories and one lowered module.
pub const TEMPORARY: i64 = 2_097_152;
const VALUE_STACK: i64 = 32_768;
const LINEAR: usize = 327_680;

/// What the scan reads off the lowered modules. Sums over the roster, and maxima from `largest` to `depth` and for `data`.
#[derive(Clone, Copy, Default, Debug)]
pub struct Shape { pub code: usize, pub functions: usize, pub largest: usize, pub params: usize, pub results: usize, pub frame: usize,
    pub depth: usize, pub table: usize, pub data: usize, pub other: usize, pub linear: usize }
/// The same fields in the same order.
pub const LIMITS: [(&str, usize); 11] = [("bytes of code", 20_480), ("functions", 512), ("bytes in one function", 8_192), ("parameters", 32), ("results", 2),
    ("slots in one frame", 4_096), ("nested blocks", 256), ("table entries", 4_096), ("bytes of data in one guest", 106_496), ("bytes outside code and data", 4_096), ("bytes of linear memory", LINEAR)];

impl Shape {
    fn fields(&self) -> [usize; 11] { [self.code, self.functions, self.largest, self.params, self.results, self.frame, self.depth, self.table, self.data, self.other, self.linear] }
    /// The first limit that this roster passes.
    fn check(&self, limited: bool) -> Result<(), &'static str> {
        match self.fields().iter().zip(LIMITS).find(|(x, l)| limited && **x > l.1) { Some((_, l)) => Err(l.0), None => Ok(()) }
    }
    /// Adds one module and, if `limited`, stops at the first limit passed. The first pass reads the headers and the declarations and
    /// allocates only the types, after it knows the size of their section. Only then the second pass validates.
    fn add(&mut self, bytes: &[u8], limited: bool) -> Result<(), &'static str> {
        const INVALID: &str = "not a valid module";
        let mut types = Vec::new();
        let (mut at, mut data) = (0, 0);
        for payload in Parser::new(0).parse_all(bytes) {
            let payload = payload.map_err(|_| INVALID)?;
            // everything up to the end of this section counts as other, but for code and data
            let end = match &payload { Payload::Version { range, encoding: Encoding::Module, .. } => range.end, Payload::Version { .. } => return Err(INVALID), p => p.as_section().map_or(at, |(_, r)| r.end) };
            self.other += end - at;
            at = end;
            match &payload {
                Payload::CodeSectionStart { range, count, .. } => { self.other -= range.len(); self.code += range.len(); self.functions += *count as usize; }
                Payload::CodeSectionEntry(body) => self.largest = self.largest.max(body.range().len()),
                // the headers of the segments stay in `other`, so their number is limited too
                Payload::DataSection(r) => {
                    self.other -= r.range().len();
                    let mut last = r.range().start;
                    for d in r.clone().into_iter_with_offsets() {
                        let (_, d) = d.map_err(|_| INVALID)?;
                        self.other += d.range.end - last - d.data.len();
                        last = d.range.end;
                        data += d.data.len();
                        self.data = self.data.max(data);
                        self.check(limited)?;
                    }
                }
                _ => {}
            }
            self.check(limited)?;
            match &payload {
                Payload::TypeSection(r) => for t in r.clone().into_iter_err_on_gc_types() {
                    let t = t.map_err(|_| INVALID)?;
                    types.push(t.params().len());
                    self.params = self.params.max(t.params().len());
                    self.results = self.results.max(t.results().len());
                    self.check(limited)?;
                },
                Payload::TableSection(r) => for t in r.clone() { self.table = self.table.saturating_add(t.map_err(|_| INVALID)?.ty.initial as usize); },
                Payload::MemorySection(r) => for m in r.clone() {
                    let m = m.map_err(|_| INVALID)?;
                    let page = 1usize.checked_shl(m.page_size_log2.unwrap_or(16)).ok_or(INVALID)?;
                    self.linear = self.linear.saturating_add((m.initial as usize).saturating_mul(page));
                },
                _ => {}
            }
            self.check(limited)?;
        }
        let mut validator = Validator::new_with_features(WasmFeatures::default() | WasmFeatures::CUSTOM_PAGE_SIZES);
        let mut allocs = FuncValidatorAllocations::default();
        for payload in Parser::new(0).parse_all(bytes) {
            let ValidPayload::Func(func, body) = validator.payload(&payload.map_err(|_| INVALID)?).map_err(|_| INVALID)? else { continue };
            let mut func = func.into_validator(allocs);
            func.read_locals(&mut body.get_binary_reader()).map_err(|_| INVALID)?;
            let mut ops = body.get_operators_reader().map_err(|_| INVALID)?;
            while !ops.eof() {
                let (op, at) = ops.read_with_offset().map_err(|_| INVALID)?;
                func.op(at, &op).map_err(|_| INVALID)?;
                self.frame = self.frame.max((func.len_locals() + func.operand_stack_height()) as usize);
                self.depth = self.depth.max((func.control_stack_height() as usize).saturating_sub(1)); // the function itself is one frame
                // a loop, a block or an if copies its parameters and results, so they count as results
                if let Operator::Block { blockty: BlockType::FuncType(t) } | Operator::Loop { blockty: BlockType::FuncType(t) } | Operator::If { blockty: BlockType::FuncType(t) } = op {
                    self.results = self.results.max(types[t as usize]);
                }
                self.check(limited)?;
            }
            allocs = func.into_allocations();
        }
        Ok(())
    }
    /// The figures of valid guests without any limit.
    pub fn of(guests: &[Vec<u8>]) -> Shape { let mut s = Shape::default(); for g in guests { s.add(g, false).unwrap(); } s }
}

/// The scan of a roster, one module after the other: the limit that refuses it, and the most memory that the scan held.
pub fn scan(guests: &[Vec<u8>]) -> (Result<(), &'static str>, i64) {
    meter::linear_sizes(&[]);
    let start = meter::begin();
    let mut shape = Shape::default();
    let result = guests.iter().try_for_each(|g| shape.add(g, true));
    (result, meter::now().since(start).peak)
}

/// Bytes of the interpreter without value stack and linear memory, and of the whole trial.
#[derive(Clone, Copy, Debug)]
pub struct Trial { pub kept: i64, pub rounded: i64, pub peak: i64, pub temporary: i64, pub loaded: usize, pub linear: i64 }

/// Loads the guests in order. With `stop` it ends after the first module or instance that passes a limit.
pub fn load(guests: &[Vec<u8>], stop: bool) -> Result<Trial, String> {
    let sizes: Vec<usize> = guests.iter().map(|g| Shape::of(std::slice::from_ref(g)).linear).collect();
    meter::linear_sizes(&sizes);
    let start = meter::begin();
    let engine = Engine::new(&config());
    let mut link: Linker<()> = Linker::new(&engine);
    crate::imports(&mut link);
    // the trusted registration probe: 64 real frames with 24 i64 locals, in its own store. It creates the value stack.
    {
        let mut s = Store::new(&engine, ());
        let i = Linker::new(&engine).instantiate_and_start(&mut s, &Module::new(&engine, &depth_probe()[..]).unwrap()).unwrap();
        let f: TypedFunc<i32, i32> = i.get_typed_func(&s, "deep").unwrap();
        s.set_fuel(4096).unwrap();
        assert_eq!(f.call(&mut s, 64).unwrap(), 64);
    }
    let mut t = Trial { kept: 0, rounded: 0, peak: 0, temporary: meter::now().since(start).all, loaded: 0, linear: 0 };
    let mut store = Store::new(&engine, ());
    let mut calls = Vec::with_capacity(8);
    let note = |t: &mut Trial, bytes: usize| {
        let r = meter::now().since(start);
        t.peak = t.peak.max(r.peak - VALUE_STACK);
        t.temporary = t.temporary.max(r.all + bytes as i64);
        stop && (t.peak > INTERPRETER || t.temporary > TEMPORARY)
    };
    for (k, g) in guests.iter().enumerate() {
        t.loaded = k + 1;
        let made = Module::new(&engine, &g[..]).map_err(|e| e.to_string());
        if note(&mut t, g.len()) { return Ok(t); }
        let i = link.instantiate_and_start(&mut store, &made?).map_err(|e| e.to_string())?;
        if let Some(f) = i.get_func(&store, "sapphire_tick_batch") { calls.push(f); }
        if note(&mut t, g.len()) { return Ok(t); }
    }
    drop(link);
    let end = meter::now().since(start);
    (t.kept, t.rounded, t.linear) = (end.live - VALUE_STACK, end.rounded - VALUE_STACK, end.linear);
    assert_eq!(t.linear, sizes.iter().sum::<usize>() as i64);
    Ok(t)
}

/// The scan and then the trial, with the scan and the module that it reads in the temporary memory.
fn admit(guests: &[Vec<u8>]) -> Result<Trial, String> {
    let (result, held) = scan(guests);
    let held = held + guests.iter().map(Vec::len).max().unwrap_or(0) as i64;
    match result {
        Err(over) => Err(format!("refused before the trial: {over}")),
        Ok(()) if held > TEMPORARY => Err(format!("refused before the trial: temporary {held} B")),
        Ok(()) => load(guests, true).map(|t| Trial { temporary: t.temporary.max(held), ..t }).map_err(|e| format!("refused by Wasmi: {e}")),
    }
}
/// What the loader answers. Each refusal is the same error, and nothing has entered the arena.
pub fn verdict(guests: &[Vec<u8>]) -> String {
    match admit(guests) {
        Err(e) => e,
        Ok(t) if t.temporary > TEMPORARY => format!("refused: temporary {} B", t.temporary),
        Ok(t) if t.peak > INTERPRETER => format!("refused in guest {}: interpreter {} B, temporary {} B", t.loaded, t.peak, t.temporary),
        Ok(t) => format!("admitted: kept {} B, peak {} B, temporary {} B", t.kept, t.peak, t.temporary),
    }
}

fn list(n: usize, f: &dyn Fn(usize, &mut Vec<u8>)) -> Vec<u8> { let mut o = Vec::new(); leb(&mut o, n as u64); for k in 0..n { f(k, &mut o); } o }
fn func_type(params: &[u8], results: &[u8]) -> Vec<u8> {
    let mut o = vec![0x60];
    for x in [params, results] { leb(&mut o, x.len() as u64); o.extend(x); }
    o
}
/// One-byte pages, so that any size is legal.
fn memory(bytes: usize) -> Vec<u8> { let mut o = vec![1, 9]; leb(&mut o, bytes as u64); leb(&mut o, bytes as u64); o.push(0); o }
/// The other sections in their order, with an exported memory.
fn with_memory(bytes: usize, rest: &[(u8, Vec<u8>)]) -> Vec<u8> {
    let mut all: Vec<(u8, Vec<u8>)> = rest.to_vec();
    all.push((5, memory(bytes)));
    if rest.iter().all(|x| x.0 != 7) { all.push((7, b"\x01\x06memory\x02\x00".to_vec())); }
    let at = |id: u8| [1, 2, 3, 4, 5, 6, 7, 9, 12, 10, 11, 0].iter().position(|x| *x == id);
    all.sort_by_key(|x| at(x.0));
    module(&all)
}

/// A body: `open`, as many times `unit` as fit, `close`. Function and blocks have `results` values of type `kind`.
struct Pattern { name: String, results: usize, kind: u8, locals: Vec<u8>, open: Vec<u8>, unit: Vec<u8>, close: Vec<u8> }
/// Types 0 to 3 of a hostile module: the functions `i32 -> results`, `-> results`, `results -> results` and `->`.
/// A constant stays a constant on the stack, so every branch writes it out again. A v128 has the longest one.
fn patterns(counts: &[usize]) -> Vec<Pattern> {
    let mut all = Vec::new();
    let pushes: [(&str, u8, Vec<u8>); 7] = [("i32 local", 0x7f, vec![0x20, 0]), ("i32 constant", 0x7f, vec![0x41, 1]), ("i64 constant", 0x7e, [&[0x42][..], &[0xff; 8], &[0x3f]].concat()),
        ("f32 constant", 0x7d, vec![0x43, 1, 2, 3, 4]), ("f64 constant", 0x7c, vec![0x44, 1, 2, 3, 4, 5, 6, 7, 8]), ("v128 local", 0x7b, vec![0x20, 1]), ("v128 constant", 0x7b, [vec![0xfd, 0x0c], (1..=16).collect()].concat())];
    for &r in counts { for (what, kind, push) in &pushes {
        if r == 0 && *what != "i32 local" { continue; }
        let pre = push.repeat(r);
        let mut add = |name: &str, open: &[u8], unit: &[u8], close: &[u8]| all.push(Pattern { name: format!("{name}, {r} {what} results"), results: r, kind: *kind,
            locals: if *kind == 0x7b { vec![1, 1, 0x7b] } else { vec![0] }, open: open.to_vec(), unit: unit.to_vec(), close: close.to_vec() });
        add("br_if", &pre, &[0x20, 0, 0x0d, 0], &[]);
        add("br_if in a block", &[&[2, 1][..], &pre].concat(), &[0x20, 0, 0x0d, 0], &[0x0b]);
        add("br_if in a loop", &[&pre[..], &[3, 2], &[0x1a].repeat(r), &pre].concat(), &[0x20, 0, 0x0d, 0], &[0x0b]);
        add("br_if and if", &pre, &[0x20, 0, 4, 2, 0x0b, 0x20, 0, 0x0d, 0], &[]);
        add("if", &pre, &[0x20, 0, 4, 2, 0x0b], &[]);
        add("if and else", &pre, &[0x20, 0, 4, 2, 5, 0x0b], &[]);
        add("nested if", &pre, &[[0x20, 0, 4, 2].repeat(200), vec![0x0b; 200]].concat(), &[]);
        add("nested if and else", &pre, &[[0x20, 0, 4, 2].repeat(200), [5, 0x0b].repeat(200)].concat(), &[]);
        add("nested blocks", &pre, &[[2, 2].repeat(250), [0x0b].repeat(250)].concat(), &[]);
        if matches!(kind, 0x7b | 0x7f) && r > 0 { add("local.tee", &pre, &[0x22, u8::from(*kind == 0x7b)], &[]); }
        add("pushed operands", &[], &[0x20, 0], &[&pre[..], &[0x0f]].concat());
        add("return in an if", &[], &[&[0x20, 0, 4, 0x40][..], &pre, &[0x0f, 0x0b]].concat(), &pre);
        add("calls", &[], &[0x20, 0, 0x10, 0], &[0x0f]);
        for (n, count) in [(1usize, &[1u8][..]), (4, &[4]), (32, &[32]), (1000, &[0xe8, 7]), (4000, &[0xa0, 0x1f]), (8000, &[0xc0, 0x3e])] {
            // a block inside the function has another height, so each target copies
            add(&format!("br_table with {n} targets"), &pre, &[&[2, 2, 0x20, 0, 0x0e][..], count, &[0, 1].repeat(n.div_ceil(2))[..n], &[0, 0x0b]].concat(), &[]);
        }
        // 4,000 locals of the same type
        let last = &all[all.len() - 1];
        let many = Pattern { name: format!("4,000 locals and br_if, {r} {what} results"), locals: vec![1, 0xa0, 0x1f, last.kind], open: pre.clone(), unit: vec![0x20, 0, 0x0d, 0], close: vec![], ..*last };
        all.push(many);
    } }
    let mut add = |name: &str, locals: &[u8], unit: &[u8], close: &[u8]| all.push(Pattern { name: name.into(), results: 0, kind: 0x7f, locals: locals.to_vec(), open: vec![], unit: unit.to_vec(), close: close.to_vec() });
    if counts.contains(&0) {
        add("pushed locals kept by a local.set", &[1, 1, 0x7f], &[0x20, 1], &[0x41, 1, 0x21, 1, 0x0f]);
        add("4,000 locals, if and else", &[1, 0xa0, 0x1f, 0x7f], &[0x20, 0, 4, 0x40, 5, 0x0b], &[]);
        add("empty loops", &[0], &[3, 0x40, 0x0b], &[]);
        add("nothing", &[0], &[], &[]);
    }
    all
}
/// `functions` bodies in about `code` bytes that take the patterns in turn, then `empty` ones, plus other sections and a memory.
fn hostile(patterns: &[&Pattern], functions: usize, empty: usize, code: usize, memory: usize, rest: &[(u8, Vec<u8>)]) -> Vec<u8> {
    let each = (code - 2 - 3 * empty) / functions - if code / functions > 127 { 2 } else { 1 };
    let bodies = list(functions + empty, &|k, o| {
        if k >= functions { return o.extend([2, 0, 0x0b]); }
        let p = patterns[k % patterns.len()];
        let room = each.saturating_sub(p.locals.len() + p.open.len() + p.close.len() + 1);
        let mut b = [&p.locals[..], &p.open].concat();
        if !p.unit.is_empty() { b.extend(p.unit.repeat(room / p.unit.len())); }
        b.extend(&p.close);
        b.push(0x0b);
        leb(o, b.len() as u64);
        o.extend(b);
    });
    let r = vec![patterns[0].kind; patterns[0].results];
    let mut all = rest.to_vec();
    let mut types = vec![func_type(&[0x7f], &r), func_type(&[], &r), func_type(&r, &r), func_type(&[], &[])];
    if let Some(k) = all.iter().position(|x| x.0 == 1) { types.extend(vec![func_type(&[], &[]); all.remove(k).1.len() / 3]); }
    all.push((1, list(types.len(), &|k, o| o.extend(&types[k]))));
    all.push((3, list(functions + empty, &|k, o| o.push(if k < functions { 0 } else { 3 }))));
    all.push((10, bodies));
    with_memory(memory, &all)
}
/// Sections of about `n` bytes that cost memory without code. A type section is a request to add equal types.
fn fillers(n: usize) -> Vec<(&'static str, Vec<(u8, Vec<u8>)>)> {
    vec![("", vec![]),
        ("equal types", vec![(1, vec![0; n])]),
        ("globals", vec![(6, list(n / 5, &|_, o| o.extend([0x7f, 0, 0x41, 0, 0x0b])))]),
        ("empty data segments", vec![(12, { let mut o = Vec::new(); leb(&mut o, n as u64 / 2); o }), (11, list(n / 2, &|_, o| o.extend([1, 0])))]),
        ("empty element segments", vec![(9, list(n / 3, &|_, o| o.extend([1, 0, 0])))]),
        ("empty custom sections", (0..n / 2).map(|_| (0, vec![0])).collect()),
        ("empty imports", vec![(2, list(n / 4, &|_, o| o.extend([0, 0, 0, 3])))]),
        ("exports", vec![(7, list(n / 5, &|k, o| if k == 0 { o.extend(b"\x06memory\x02\x00") } else { o.extend([2, 0x21 + (k / 90) as u8, 0x21 + (k % 90) as u8, 2, 0]) }))]),
        ("4096 table entries", vec![(4, list(1, &|_, o| { o.extend([0x70, 1]); leb(o, 4096); leb(o, 4096); }))])]
}

/// One passive segment, which stays in the instance.
fn passive(bytes: usize) -> Vec<u8> { list(1, &|_, o| { o.push(1); leb(o, bytes as u64); o.extend(vec![7u8; bytes]); }) }

/// Hostile rosters inside the limits of the scan: the most temporary memory that the loader ever holds.
fn search() -> i64 {
    /// What makes a roster: patterns, functions with code, empty functions, bytes of code, filler and its bytes, passive data, data of the guest before it.
    #[derive(Clone, Copy)]
    struct Roster { mix: [usize; 4], kinds: usize, functions: usize, empty: usize, code: usize, filler: usize, bytes: usize, data: usize, kept: usize }
    let all = patterns(&[0, 1, 2]);
    let mut best = (0, String::new());
    let (mut tested, mut refused, mut held) = (0, 0, 0);
    let mut test = |r: Roster| -> i64 {
        let mix: Vec<&Pattern> = r.mix[..r.kinds].iter().map(|k| &all[*k]).collect();
        if mix.iter().any(|p| (p.results, p.kind) != (mix[0].results, mix[0].kind)) { return 0; }
        let (filler, mut sections) = fillers(r.bytes).swap_remove(r.filler);
        if r.data > 0 {
            if sections.iter().any(|x| x.0 == 11) { return 0; }
            sections.push((11, passive(r.data)));
        }
        let mut roster = vec![hostile(&mix, r.functions, r.empty, r.code, 12_288, &sections)];
        // the first guest already keeps most of the interpreter limit without code, and holds most of the linear memory
        if r.kept > 0 { roster.insert(0, with_memory(LINEAR - 12_288, &[(11, passive(r.kept))])); }
        let (result, bytes) = scan(&roster);
        held = held.max(bytes);
        if result.is_err() { return 0; }
        tested += 1;
        let Ok(t) = admit(&roster) else { return 0 };
        if t.temporary > TEMPORARY || t.peak > INTERPRETER { refused += 1; }
        if t.temporary > best.0 {
            best = (t.temporary, format!("{} x{}, {} empty functions, {} B of code, {} B of {}, {} B of data, after a guest with {} B of data", mix.iter().map(|p| &p.name[..]).collect::<Vec<_>>().join(" + "),
                r.functions, r.empty, r.code, r.bytes, if filler.is_empty() { "nothing" } else { filler }, r.data, r.kept));
        }
        t.temporary
    };
    let kinds = fillers(8).len();
    let (functions_most, code, bytes) = (LIMITS[1].1, LIMITS[0].1 - 6, LIMITS[9].1 - 200);
    let mut top: Vec<(i64, Roster)> = Vec::new();
    for p in 0..all.len() { for functions in [1, 3, 4, 8] { for empty in [0, 440] { for filler in 0..kinds { for (data, kept) in [(0, 0), (0, 80_000), (106_300, 0), (106_300, 80_000)] {
        let r = Roster { mix: [p; 4], kinds: 1, functions, empty, code, filler, bytes, data, kept };
        top.push((test(r), r));
    } } } } }
    // then random changes of the 32 best rosters
    let mut rng = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = move |n: usize| { rng ^= rng >> 12; rng ^= rng << 25; rng ^= rng >> 27; (rng.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 33) as usize % n };
    for _ in 0..12_000 {
        top.sort_by_key(|x| -x.0);
        top.truncate(32);
        let mut r = top[next(top.len())].1;
        for _ in 0..1 + next(3) { match next(8) {
            0 => { r.kinds = 1 + next(4); let k = next(4); r.mix[k] = next(all.len()); }
            1 => r.functions = [3, 4, 5, 6, 8, 12, 24][next(7)],
            2 => r.code = code / 2 + next(code / 2 + 1),
            3 => r.filler = next(kinds),
            4 => r.bytes = bytes / 4 + next(bytes * 4 / 5),
            5 => r.empty = next(functions_most - 24),
            6 => r.data = 60_000 + next(46_490),
            _ => r.kept = 60_000 + next(30_000),
        } }
        let bytes = test(r);
        if bytes > top[top.len() - 1].0 { top.push((bytes, r)); }
    }
    println!("the scan of one of these rosters takes at most {held} B and frees them before the trial");
    println!("{tested} hostile rosters inside the limits of the scan, {refused} of them refused in the trial: at most {} B of temporary memory ({})", best.0, best.1);
    best.0
}

/// What hostile modules take when no scan refuses them. Only that with 8,000 functions also passes the limit on the code.
fn without_limits() {
    let show = |name: &str, guests: &[Vec<u8>]| {
        let t = load(guests, false);
        println!("{name:40} code {:5} | {} | {}", Shape::of(guests).code, match &t { Ok(t) => format!("interpreter {:8} B temporary {:8} B", t.peak, t.temporary), Err(e) => e.clone() }, verdict(guests));
    };
    let one = |results: usize, unit: Vec<u8>, close: &[u8]| Pattern { name: String::new(), results, kind: 0x7f, locals: vec![0], open: vec![], unit, close: close.to_vec() };
    let none = one(0, vec![], &[]);
    let code = LIMITS[0].1 - 6;
    for n in [512, 513, 6825, 8000] { show(&format!("{n} empty functions"), &[hostile(&[&none], n, 0, 24_576, 12_288, &[])]); }
    for (name, functions) in [("br_if, 32 i32 local results", 1), ("br_if, 4 v128 constant results", 3), ("calls, 32 i32 local results", 8), ("br_table with 8000 targets, 0 i32 local results", 1)] {
        let p = patterns(&[0, 4, 32]).into_iter().find(|p| p.name == name).unwrap();
        show(&format!("{name}, x{functions}"), &[hostile(&[&p], functions, 0, code, 12_288, &[])]);
    }
    show("calls, 1000 i32 results, x512", &[hostile(&[&one(1000, vec![0x20, 0, 0x10, 0], &[0x0f])], 512, 0, code, 12_288, &[])]);
    show("6000 nested blocks", &[hostile(&[&one(0, [[2, 0x40].repeat(6000), vec![0x0b; 6000]].concat(), &[])], 1, 0, code, 12_288, &[])]);
    show("a table of 1000000 entries", &[hostile(&[&none], 1, 0, 16, 12_288, &[(4, vec![1, 0x70, 1, 0xc0, 0x84, 0x3d, 0xc0, 0x84, 0x3d])])]);
    // with 4 results, 24 KiB of code and 8 KiB outside code and data, all else inside the limits
    let p = patterns(&[4]).into_iter().find(|p| p.name == "br_if, 4 v128 constant results").unwrap();
    let mut sections = fillers(7_600).swap_remove(1).1;
    sections.push((11, passive(106_300)));
    show("two guests, br_if, 4 v128 constant results, x3", &[with_memory(LINEAR - 12_288, &[(11, passive(80_000))]), hostile(&[&p], 3, 0, 24_570, 12_288, &sections)]);
}

/// The scan of modules far outside its limits. It has to stop before it allocates for what it will refuse.
fn scan_stops() {
    let mut most = 0;
    let mut show = |name: &str, g: Vec<u8>| {
        let (result, held) = scan(std::slice::from_ref(&g));
        println!("scan of {name}: {held} B held, module {} B, refused: {}", g.len(), result.unwrap_err());
        most = most.max(held);
    };
    let distinct = |n: usize| (1u8, list(n, &|k, o| { let p: Vec<u8> = (0..20).map(|b| if k >> b & 1 == 1 { 0x7f } else { 0x7e }).collect(); o.extend(func_type(&p, &[])) }));
    let body = |b: &[u8]| list(1, &|_, o| { leb(o, b.len() as u64); o.extend(b); });
    let guest = |code: Vec<u8>| with_memory(12_288, &[(1, list(1, &|_, o| o.extend(func_type(&[], &[])))), (3, vec![1, 0]), (10, code)]);
    let nested = |n: usize| [vec![0], [2, 0x40].repeat(n), vec![0x0b; n + 1]].concat();
    for n in [10_000, 1_000_000] { show(&format!("{n} distinct types"), with_memory(12_288, &[distinct(n)])); }
    show("a type with 1000 parameters", with_memory(12_288, &[(1, list(1, &|_, o| o.extend(func_type(&[0x7f; 1000], &[]))))]));
    show("1000000 globals", with_memory(12_288, &[(6, list(1_000_000, &|_, o| o.extend([0x7f, 0, 0x41, 0, 0x0b])))]));
    show("1000000 empty data segments", with_memory(12_288, &[(11, list(1_000_000, &|_, o| o.extend([1, 0])))]));
    show("1000000 empty custom sections", with_memory(12_288, &vec![(0, vec![0]); 1_000_000]));
    show("1000000 empty functions", with_memory(12_288, &[(1, list(1, &|_, o| o.extend(func_type(&[], &[])))), (3, list(1_000_000, &|_, o| o.push(0))), (10, list(1_000_000, &|_, o| o.extend([2, 0, 0x0b])))]));
    show("100000 nested blocks", guest(body(&nested(100_000))));
    show("2700 nested blocks", guest(body(&nested(2_700))));
    show("200 locals and 4000 pushed operands", guest(body(&[vec![1, 0xc8, 1, 0x7f], [0x20, 0].repeat(4_000), vec![0x0f, 0x0b]].concat())));
    show("a function with 50000 locals", guest(body(&[1, 0xd0, 0x86, 3, 0x7f, 0x0b])));
    show("a function with 2000 groups of locals", guest(body(&[[0xd0, 0x0f].to_vec(), [3, 0x7f, 3, 0x7e].repeat(1_000), vec![0x0b]].concat())));
    show("a code section that claims 4294967295 bodies", guest(vec![0xff, 0xff, 0xff, 0xff, 0x0f]));
    show("two memories of 2^48 B", module(&[(5, [vec![2], [4, 0x80, 0x80, 0x80, 0x80, 0x10].repeat(2)].concat())]));
    show("a truncated module", { let mut g = guest(body(&nested(10))); g.truncate(g.len() - 5); g });
    show("a component", b"\0asm\x0d\0\x01\0".to_vec());
    println!("the scan of these modules holds at most {most} B");
    assert!(most <= 131_072);
    assert!(scan(&[guest(body(&nested(256)))]).0.is_ok() && scan(&[guest(body(&nested(257)))]).0 == Err("nested blocks"));
}

pub fn run() {
    without_limits();
    scan_stops();
    assert!(search() <= TEMPORARY);
}
