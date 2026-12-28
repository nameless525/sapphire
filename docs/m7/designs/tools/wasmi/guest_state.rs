//! Is a reset guest equal to a fresh one inside Wasmi 2.0.6? Part of guest_reset.rs. Run it with
//! `verify.py --guest-state`. The output is deterministic and equals guest_state.txt. No times.
//!
//! Each generated guest runs twice: one instance is reset with `DirtyLines` before each entry, the
//! other is a new instance that gets the same header and blackboard. After each reset and after each
//! call both must agree in every byte of memory, the stack pointer, the result, the trap and the fuel.
//! `admit` is the part of the Stage-A scan that this needs. The controls show what leaks without a rule.
use super::*;
use wasmi::{Caller, Error, Global, Val};
use wasmparser::{ExternalKind, Operator, Parser, Payload, TypeRef, ValType};

const HOST: &str = "SAPPHIRE_MOD_HOST";
const IMPORTS: [&str; 8] = [
    "abi_read_view", "abi_emit_batch", "abi_eval_batch", "abi_stage_batch",
    "abi_mask_batch", "abi_state_batch", "abi_draw_batch", "abi_flow_batch",
];
/// Module name of the two checks that the lowering adds. An author may not import it.
const BARRIER: &str = "sapphire_barrier";
const SP: &str = "sapphire_sp";
const COOKED: usize = 0x3000;
const ROOM: u64 = 20_000; // enough for every generated call that ends
const VARIANTS: usize = 4;
const WIDTHS: [usize; 5] = [1, 2, 4, 8, 16];
const PASSIVE: usize = 200; // bytes in the passive data segment

/// The bitmap sizes that the design gives for the two profiles.
enum Tracker {
    Ml(DirtyLines<LINE_WORDS_ML, LINE_SUM_ML>),
    Da(Box<DirtyLines>),
}

impl Tracker {
    fn new(size: usize) -> Self {
        if size <= 320 * 1024 { Self::Ml(DirtyLines::new(size)) } else { Self::Da(Box::new(DirtyLines::new(size))) }
    }
    fn mark(&mut self, addr: usize, len: usize) {
        match self {
            Self::Ml(l) if (1..=16).contains(&len) => l.mark_store_le16(addr, len),
            Self::Da(l) if (1..=16).contains(&len) => l.mark_store_le16(addr, len),
            Self::Ml(l) => l.mark_range(addr, len),
            Self::Da(l) => l.mark_range(addr, len),
        }
    }
    fn drain(&mut self, mem: &mut [u8], baseline: &[u8]) -> usize {
        match self {
            Self::Ml(l) => l.drain_into(mem, baseline),
            Self::Da(l) => l.drain_into(mem, baseline),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Fault {
    None,
    /// Mark only the line of the first byte.
    FirstLineOnly,
    /// Do not mark what a host function writes.
    HostWriteUnmarked,
    /// Do not restore the stack pointer.
    KeepStackPointer,
    /// Do not give the blackboard back after a trap or a canceled call.
    KeepBlackboard,
}

struct Host {
    lines: Tracker,
    memory: Option<Memory>,
    size: usize,
    /// The host's SharedHostPage. No test covers it: it is never mapped into the guest, and no import writes it.
    page: [u8; 4096],
    fault: Fault,
}

/// The Stage-A rule. The sum stays 64 bits wide, so an address plus offset cannot wrap.
fn check(size: usize, addr: i32, offset: i32, len: i32, write: bool) -> Result<usize, TrapCode> {
    let start = u64::from(addr as u32) + u64::from(offset as u32);
    let end = start + u64::from(len as u32);
    let floor = if write { BOARD } else { HOT } as u64;
    if end > size as u64 || (len != 0 && start < floor) {
        return Err(TrapCode::MemoryOutOfBounds);
    }
    Ok(start as usize)
}

fn on_store(host: &mut Host, addr: i32, offset: i32, len: i32) -> Result<(), TrapCode> {
    let start = check(host.size, addr, offset, len, true)?;
    let len = if host.fault == Fault::FirstLineOnly { len.min(1) } else { len };
    host.lines.mark(start, len as usize);
    Ok(())
}

/// Fixture of `abi_read_view`: an 8 B request (offset, length) selects bytes of the shared page.
fn read_view(mut caller: Caller<'_, Host>, req: i32, len: i32, out: i32) -> Result<(), Error> {
    let host = caller.data();
    let (size, memory) = (host.size, host.memory.unwrap());
    if len != 8 {
        return Err(TrapCode::MemoryOutOfBounds.into());
    }
    let at = check(size, req, 0, 8, false)?;
    let row: [u8; 8] = memory.data(&caller)[at..at + 8].try_into().unwrap(); // copied before any write
    let word = |i: usize| u32::from_le_bytes(row[i..i + 4].try_into().unwrap()) as usize;
    let from = word(0) % 4096;
    let count = (word(4) % 257).min(4096 - from);
    let fuel = caller.get_fuel()?;
    let price = 1 + count as u64 / 64;
    if fuel < price {
        return Err(TrapCode::OutOfFuel.into());
    }
    caller.set_fuel(fuel - price)?;
    let to = check(size, out, 0, count as i32, true)?;
    let (mem, host) = memory.data_and_store_mut(&mut caller);
    if host.fault != Fault::HostWriteUnmarked {
        host.lines.mark(to, count);
    }
    mem[to..to + count].copy_from_slice(&host.page[from..from + count]);
    Ok(())
}

#[derive(Clone, Copy, Debug)]
enum Op {
    Store { width: usize, addr: u32, offset: u32, value: u64 },
    StoreLane { width: usize, addr: u32, lane: u8, value: u64 },
    Fill { dst: u32, value: u8, len: u32 },
    Copy { dst: u32, src: u32, len: u32 },
    Init { dst: u32, src: u32, len: u32 },
    ReadView { req: u32, dst: u32 },
    Load { width: usize, addr: u32 },
    DirtyLocals(i64),
    ReadLocals,
    SetSp(i32),
    ReadSp,
    /// Fixed code without a barrier, for the controls. True if it leaves an i32.
    Raw(&'static [u8], bool),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    Return,
    Unreachable,
    DivideByZero,
    Spin,
    Recurse,
}
type Script = (Vec<Op>, End);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Build {
    Authored,
    Lowered,
}

/// What the guest exports as `sapphire_sp`.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Pointer {
    #[default]
    MutableI32,
    ImmutableI32,
    MutableI64,
    /// No such export, and no mutable global.
    Absent,
}

/// What differs from the plain guest, for the controls only.
#[derive(Clone, Copy, Default)]
struct Shape {
    extra_global: bool,
    extra_pages: usize,
    pointer: Pointer,
    /// Offset expression of one more active data segment with four bytes 0xee.
    extra_data: Option<&'static [u8]>,
}

fn sleb(out: &mut Vec<u8>, mut x: i64) {
    loop {
        let byte = (x & 127) as u8;
        x >>= 7;
        if (x == 0 && byte & 64 == 0) || (x == -1 && byte & 64 != 0) {
            return out.push(byte);
        }
        out.push(byte | 128);
    }
}
fn i32c(out: &mut Vec<u8>, x: u32) {
    out.push(0x41);
    sleb(out, i64::from(x as i32));
}
fn name(out: &mut Vec<u8>, text: &str) {
    leb(out, text.len());
    out.extend(text.as_bytes());
}
fn items(list: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    leb(&mut out, list.len());
    list.iter().for_each(|item| out.extend(item));
    out
}
fn cooked(size: usize) -> Vec<(usize, Vec<u8>)> {
    let bytes = |n: usize, k: usize| (0..n).map(|i| (i * 73 + k) as u8 | 1).collect();
    if size < COOKED + 1024 {
        return Vec::new(); // no room above 0x3000
    }
    vec![(COOKED, bytes(300, 9)), (size - 131, bytes(131, 77))]
}

/// Encode one guest. Locals of a variant: 0 accumulator, 1 address, 2..=13 i64.
fn module(size: usize, scripts: &[Script], build: Build, shape: Shape) -> Vec<u8> {
    let lowered = build == Build::Lowered;
    let mut m = b"\0asm\x01\0\0\0".to_vec();
    section(&mut m, 1, &[3, 0x60, 2, 0x7f, 0x7f, 1, 0x7f, 0x60, 3, 0x7f, 0x7f, 0x7f, 0, 0x60, 0, 1, 0x7f]);
    let mut imports = vec![(HOST, "abi_read_view")];
    if lowered {
        imports.extend([(BARRIER, "load"), (BARRIER, "store")]);
    }
    let base = imports.len();
    let rows: Vec<_> = imports.iter().map(|(module, field)| {
        let mut row = Vec::new();
        name(&mut row, module);
        name(&mut row, field);
        row.extend([0, 1]);
        row
    }).collect();
    section(&mut m, 2, &items(&rows));
    // Two leaves, one recursion, the variants, then the entry
    let mut types = vec![vec![2u8]; 3 + scripts.len()];
    types.push(vec![0]);
    section(&mut m, 3, &items(&types));
    section(&mut m, 4, &[1, 0x70, 1, 2, 4]);
    let custom = size % 65536 != 0;
    let pages = if custom { size } else { size / 65536 };
    let mut limits = vec![1, if custom { 9 } else { 1 }];
    leb(&mut limits, pages);
    leb(&mut limits, pages + shape.extra_pages);
    if custom {
        limits.push(0);
    }
    section(&mut m, 5, &limits);
    let long = shape.pointer == Pointer::MutableI64;
    let mutable = matches!(shape.pointer, Pointer::MutableI32 | Pointer::MutableI64);
    let mut globals = vec![1 + shape.extra_global as u8, if long { 0x7e } else { 0x7f }, mutable as u8];
    i32c(&mut globals, size as u32);
    if long {
        globals[3] = 0x42; // i64.const has the same operand form
    }
    globals.push(0x0b);
    if shape.extra_global {
        globals.extend([0x7f, 1, 0x41, 0, 0x0b]);
    }
    section(&mut m, 6, &globals);
    let entry = base + 3 + scripts.len();
    let exports: Vec<_> = [("memory", 2, 0), (SP, 3, 0), ("sapphire_tick_batch", 0, entry)].iter()
        .filter(|(text, ..)| *text != SP || shape.pointer != Pointer::Absent)
        .map(|&(text, kind, index)| {
            let mut row = Vec::new();
            name(&mut row, text);
            row.push(kind);
            leb(&mut row, index);
            row
        }).collect();
    section(&mut m, 7, &items(&exports));
    let leaf = base as u8;
    section(&mut m, 9, &[2, 0, 0x41, 0, 0x0b, 2, leaf, leaf + 1, 1, 0, 2, leaf + 1, leaf]);
    let mut data: Vec<_> = cooked(size).iter().map(|(at, bytes)| {
        let mut row = vec![0];
        i32c(&mut row, *at as u32);
        row.push(0x0b);
        leb(&mut row, bytes.len());
        row.extend(bytes);
        row
    }).collect();
    if let Some(offset) = shape.extra_data {
        data.push([&[0], offset, &[0x0b, 4, 0xee, 0xee, 0xee, 0xee]].concat());
    }
    let passive = data.len();
    let mut row = vec![1];
    leb(&mut row, PASSIVE);
    row.extend((0..PASSIVE).map(|i| i as u8 | 0x80));
    data.push(row);
    section(&mut m, 12, &[data.len() as u8]);
    let body = |code: Vec<u8>| {
        let mut out = Vec::new();
        leb(&mut out, code.len());
        out.extend(code);
        out
    };
    let mut bodies = vec![
        body(vec![0, 0x41, 11, 0x0b]),
        body(vec![0, 0x41, 22, 0x0b]),
        body(vec![0, 0x10, leaf + 2, 0x41, 1, 0x6a, 0x0b]),
    ];
    for (ops, end) in scripts {
        let mut out = vec![2, 2, 0x7f, 12, 0x7e];
        for op in ops {
            emit(&mut out, *op, lowered, passive);
        }
        match end {
            End::Return => {}
            End::Unreachable => out.push(0),
            End::DivideByZero => out.extend([0x41, 1, 0x20, 0, 0x20, 0, 0x73, 0x6e, 0x1a]),
            End::Spin => out.extend([0x03, 0x40, 0x0c, 0, 0x0b]),
            End::Recurse => out.extend([0x10, leaf + 2, 0x1a]),
        }
        out.extend([0x20, 0, 0x0b]);
        bodies.push(body(out));
    }
    let mut out = vec![0];
    for k in 0..scripts.len() {
        out.extend([0x20, 0, 0x41, k as u8, 0x46, 0x04, 0x40, 0x10, leaf + 3 + k as u8, 0x0f, 0x0b]);
    }
    out.extend([0x41, 0, 0x0b]);
    bodies.push(body(out));
    section(&mut m, 10, &items(&bodies));
    section(&mut m, 11, &items(&data));
    m
}

fn emit(out: &mut Vec<u8>, op: Op, lowered: bool, passive: usize) {
    // A check comes before its access. A mark that is set too early only costs a copy.
    let guard = |out: &mut Vec<u8>, store: bool, addr: u32, offset: u32, len: u32| {
        if lowered {
            i32c(out, addr);
            i32c(out, offset);
            i32c(out, len);
            out.extend([0x10, 1 + store as u8]);
        }
    };
    // Odd addresses go through a local, so that both address forms of the interpreter run.
    let address = |out: &mut Vec<u8>, addr: u32| {
        i32c(out, addr);
        if addr & 1 == 1 {
            out.extend([0x21, 1, 0x20, 1]);
        }
    };
    let value64 = |out: &mut Vec<u8>, value: u64| {
        out.push(0x42);
        sleb(out, value as i64);
    };
    // accumulator = accumulator * 31 + the i32 that `code` leaves
    let add = |out: &mut Vec<u8>, code: &dyn Fn(&mut Vec<u8>)| {
        out.extend([0x20, 0, 0x41, 31, 0x6c]);
        code(out);
        out.extend([0x6a, 0x21, 0]);
    };
    match op {
        Op::Store { width, addr, offset, value } => {
            guard(out, true, addr, offset, width as u32);
            address(out, addr);
            value64(out, value);
            match width {
                1 => out.extend([0x3c, 0]),
                2 => out.extend([0x3d, 0]),
                4 => out.extend([0x3e, 0]),
                8 => out.extend([0x37, 0]),
                _ => out.extend([0xfd, 18, 0xfd, 11, 0]), // i64x2.splat, v128.store
            }
            leb(out, offset as usize);
        }
        Op::StoreLane { width, addr, lane, value } => {
            guard(out, true, addr, 0, width as u32);
            address(out, addr);
            value64(out, value);
            let code = 0x58 + width.trailing_zeros() as u8;
            out.extend([0xfd, 18, 0xfd, code, 0, 0, lane % (16 / width as u8)]);
        }
        Op::Fill { dst, value, len } => {
            guard(out, true, dst, 0, len);
            address(out, dst);
            i32c(out, u32::from(value));
            i32c(out, len);
            out.extend([0xfc, 11, 0]);
        }
        Op::Copy { dst, src, len } => {
            guard(out, false, src, 0, len);
            guard(out, true, dst, 0, len);
            address(out, dst);
            i32c(out, src);
            i32c(out, len);
            out.extend([0xfc, 10, 0, 0]);
        }
        Op::Init { dst, src, len } => {
            guard(out, true, dst, 0, len);
            address(out, dst);
            i32c(out, src);
            i32c(out, len);
            out.extend([0xfc, 8, passive as u8, 0]);
        }
        Op::ReadView { req, dst } => {
            i32c(out, req);
            i32c(out, 8);
            i32c(out, dst);
            out.extend([0x10, 0]); // the host function checks and marks for itself
        }
        Op::Load { width, addr } => {
            guard(out, false, addr, 0, width as u32);
            add(out, &|out| {
                address(out, addr);
                match width {
                    1 => out.extend([0x2d, 0, 0]),
                    2 => out.extend([0x2f, 0, 0]),
                    4 => out.extend([0x28, 0, 0]),
                    8 => out.extend([0x29, 0, 0, 0xa7]),
                    _ => out.extend([0xfd, 0, 0, 0, 0xfd, 27, 3]), // last lane of v128.load
                }
            });
        }
        Op::DirtyLocals(value) => {
            for local in 2..14 {
                out.push(0x42);
                sleb(out, value ^ i64::from(local));
                out.extend([0x21, local]);
            }
        }
        Op::ReadLocals => (2..14).for_each(|local| add(out, &|out| out.extend([0x20, local, 0xa7]))),
        Op::SetSp(value) => {
            i32c(out, value as u32);
            out.extend([0x24, 0]);
        }
        Op::ReadSp => add(out, &|out| out.extend([0x23, 0])),
        Op::Raw(code, false) => out.extend(code),
        Op::Raw(code, true) => add(out, &|out| out.extend(code)),
    }
}

/// The Stage-A rules that keep state out of every place that the reset does not cover. Run it on the
/// author's module, before the lowering. `size` is the admitted memory size. The type of the entry function
/// belongs to the rest of the scan. `memory.grow` needs no rule of its own: with minimum = maximum it cannot grow.
fn admit(bytes: &[u8], size: usize) -> Result<(), String> {
    let refuse = |what: String| Err(what);
    let (mut globals, mut pointer, mut memories, mut exported) = (Vec::new(), None, 0, false);
    for payload in Parser::new(0).parse_all(bytes) {
        match payload.map_err(|e| e.to_string())? {
            Payload::ImportSection(rows) => {
                for row in rows {
                    let row = row.map_err(|e| e.to_string())?;
                    if !matches!(row.ty, TypeRef::Func(_)) || row.module != HOST || !IMPORTS.contains(&row.name) {
                        return refuse(format!("import {}.{}", row.module, row.name));
                    }
                }
            }
            Payload::MemorySection(rows) => {
                for row in rows {
                    let row = row.map_err(|e| e.to_string())?;
                    let log2 = row.page_size_log2.unwrap_or(16);
                    memories += 1;
                    if row.memory64 || row.shared || !matches!(log2, 0 | 16) || row.maximum != Some(row.initial)
                        || row.initial.checked_mul(1 << log2) != Some(size as u64) {
                        return refuse("memory is not one fixed Memory32".into());
                    }
                }
            }
            Payload::GlobalSection(rows) => {
                // Imported globals are refused above, so the indexes start at the module's own globals.
                for row in rows {
                    globals.push(row.map_err(|e| e.to_string())?.ty);
                }
            }
            Payload::ExportSection(rows) => {
                for row in rows {
                    let row = row.map_err(|e| e.to_string())?;
                    match (row.name, row.kind) {
                        ("memory", kind) => exported = kind == ExternalKind::Memory,
                        (SP, ExternalKind::Global) => pointer = Some(row.index as usize),
                        (SP, _) => return refuse(format!("{SP} is not a global")),
                        _ => {}
                    }
                }
            }
            Payload::StartSection { .. } => return refuse("start function".into()),
            Payload::DataSection(rows) => {
                for row in rows {
                    let row = row.map_err(|e| e.to_string())?;
                    if let wasmparser::DataKind::Active { offset_expr, .. } = row.kind {
                        // Exactly one constant. Wasmi also accepts `i32.const a, i32.const b, i32.sub`.
                        let mut code = offset_expr.get_operators_reader();
                        let at = match (code.read(), code.read(), code.eof()) {
                            (Ok(Operator::I32Const { value }), Ok(Operator::End), true) => value as u32 as usize,
                            _ => return refuse("data offset is not one i32.const".into()),
                        };
                        if at < COOKED || at + row.data.len() > size {
                            return refuse("active data below 0x3000 or past the end".into());
                        }
                    }
                }
            }
            Payload::CodeSectionEntry(body) => {
                let mut code = body.get_operators_reader().map_err(|e| e.to_string())?;
                while !code.eof() {
                    let op = code.read().map_err(|e| e.to_string())?;
                    if matches!(op, Operator::TableSet { .. } | Operator::TableFill { .. } | Operator::TableCopy { .. }
                        | Operator::TableInit { .. } | Operator::TableGrow { .. } | Operator::ElemDrop { .. }
                        | Operator::DataDrop { .. }) {
                        return refuse(format!("{op:?}").split(' ').next().unwrap().to_string());
                    }
                }
            }
            _ => {}
        }
    }
    if memories != 1 || !exported {
        return refuse("memory count or export".into());
    }
    // The host restores this global, so it must be able to write it.
    if let Some(ty) = pointer.and_then(|index: usize| globals.get(index)) {
        if !ty.mutable || ty.content_type != ValType::I32 {
            return refuse(format!("{SP} is not a mutable i32"));
        }
    }
    match globals.iter().enumerate().find(|(index, ty)| ty.mutable && pointer != Some(*index)) {
        Some((index, _)) => refuse(format!("mutable global {index}")),
        None => Ok(()),
    }
}

fn linker(engine: &Engine) -> Linker<Host> {
    let mut linker = Linker::new(engine);
    linker.func_wrap(HOST, "abi_read_view", read_view).unwrap();
    linker.func_wrap(BARRIER, "load", |caller: Caller<'_, Host>, addr: i32, offset: i32, len: i32| {
        check(caller.data().size, addr, offset, len, false).map(|_| ()).map_err(Error::from)
    }).unwrap();
    linker.func_wrap(BARRIER, "store", |mut caller: Caller<'_, Host>, addr: i32, offset: i32, len: i32| {
        on_store(caller.data_mut(), addr, offset, len).map_err(Error::from)
    }).unwrap();
    linker
}

type Outcome = (Result<i32, TrapCode>, u64);

struct Live {
    store: Store<Host>,
    memory: Memory,
    /// The stack pointer, if the guest has one, and its first value.
    sp: Option<(Global, i32)>,
    call: TypedFunc<(i32, i32), i32>,
    baseline: Vec<u8>,
}

impl Live {
    fn new(linker: &Linker<Host>, module: &Module, size: usize, page: &[u8; 4096], fault: Fault) -> Self {
        let host = Host { lines: Tracker::new(size), memory: None, size, page: *page, fault };
        let mut store = Store::new(linker.engine(), host);
        let instance = linker.instantiate_and_start(&mut store, module).unwrap();
        let memory = instance.get_memory(&store, "memory").unwrap();
        assert_eq!(memory.data_size(&store), size);
        store.data_mut().memory = Some(memory);
        let sp = instance.get_global(&store, SP).map(|sp| (sp, sp.get(&store).i32().unwrap()));
        let call = instance.get_typed_func(&store, "sapphire_tick_batch").unwrap();
        let baseline = memory.data(&store)[SCRATCH..].to_vec();
        Self { store, memory, sp, call, baseline }
    }

    /// The warm reset of D32: header, command ring, marked lines, stack pointer. It keeps the blackboard.
    fn reset(&mut self, header: &Snapshot) -> usize {
        let (mem, host) = self.memory.data_and_store_mut(&mut self.store);
        mem[HOT..BOARD].copy_from_slice(header);
        mem[OUTPUT..SCRATCH].fill(0);
        let copied = host.lines.drain(mem, &self.baseline);
        let keep = host.fault == Fault::KeepStackPointer;
        if let Some((sp, top)) = self.sp.filter(|_| !keep) {
            sp.set(&mut self.store, Val::I32(top)).unwrap();
        }
        copied
    }

    /// Install the header and the committed blackboard in an instance that has never run.
    fn install(&mut self, header: &Snapshot, board: &[u8]) {
        let mem = self.memory.data_mut(&mut self.store);
        mem[HOT..BOARD].copy_from_slice(header);
        mem[BOARD..OUTPUT].copy_from_slice(board);
    }

    /// One entry with its own fuel. A trap or a canceled call gives the blackboard back.
    fn invoke(&mut self, variant: usize, fuel: u64, cancel: bool) -> Outcome {
        let board: [u8; OUTPUT - BOARD] = self.memory.data(&self.store)[BOARD..OUTPUT].try_into().unwrap();
        self.store.set_fuel(fuel).unwrap();
        let result = self.call.call(&mut self.store, (variant as i32, 0));
        let result = result.map_err(|error| error.as_trap_code().expect("only static trap codes"));
        let spent = fuel - self.store.get_fuel().unwrap();
        self.store.set_fuel(0).unwrap();
        if (cancel || result.is_err()) && self.store.data().fault != Fault::KeepBlackboard {
            self.memory.data_mut(&mut self.store)[BOARD..OUTPUT].copy_from_slice(&board);
        }
        (result, spent)
    }

    fn bytes(&self) -> &[u8] {
        self.memory.data(&self.store)
    }
    fn stack_pointer(&self) -> Option<i32> {
        self.sp.and_then(|(sp, _)| sp.get(&self.store).i32())
    }
}

/// xorshift64*: the same guests on every platform.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() >> 32) as usize % n
    }
    /// Mostly next to an edge: a window, a 64 B line, a 4 KiB granule, a 64 KiB page or the end.
    fn address(&mut self, size: usize, len: usize) -> u32 {
        let edge = match self.below(8) {
            0 => OUTPUT,
            1 => SCRATCH,
            2 => COOKED,
            3 => self.below(size / 64) * 64,
            4 => self.below(size / 4096) * 4096,
            5 => self.below(size / 65536 + 1) * 65536,
            6 => size - len.min(size),
            _ => self.below(size),
        };
        let addr = (edge + self.below(33)).saturating_sub(16);
        if self.below(40) == 0 {
            return addr as u32; // a refused address now and then
        }
        addr.max(BOARD).min(size - len.min(size - BOARD)) as u32
    }
    fn length(&mut self, size: usize) -> usize {
        match self.below(8) {
            0 => 0,
            1 => 63 + self.below(3),
            2 => 4095 + self.below(3),
            3 => self.below(size - BOARD),
            _ => self.below(300),
        }
    }
    fn op(&mut self, size: usize) -> Op {
        let width = WIDTHS[self.below(5)];
        let value = self.next() | 1;
        match self.below(16) {
            0..=4 => {
                let offset = [0, 0, 1, 64, 4096][self.below(5)];
                let addr = self.address(size, width);
                let offset = if addr as usize >= offset + BOARD { offset as u32 } else { 0 };
                Op::Store { width, addr: addr - offset, offset, value }
            }
            5 | 6 => {
                let width = width.min(8);
                Op::StoreLane { width, addr: self.address(size, width), lane: value as u8, value }
            }
            7 => {
                let len = self.length(size);
                Op::Fill { dst: self.address(size, len), value: value as u8, len: len as u32 }
            }
            8 | 9 => {
                let len = self.length(size);
                Op::Copy { dst: self.address(size, len), src: self.address(size, len), len: len as u32 }
            }
            10 => {
                let len = self.below(PASSIVE + 1);
                let src = self.below(PASSIVE + 1 - len) as u32;
                Op::Init { dst: self.address(size, len), src, len: len as u32 }
            }
            11 => Op::ReadView { req: self.address(size, 8), dst: self.address(size, 256) },
            12 => Op::Load { width, addr: self.address(size, width) },
            13 => Op::DirtyLocals(value as i64),
            14 => Op::ReadLocals,
            _ => [Op::ReadSp, Op::SetSp(value as i32)][self.below(2)],
        }
    }
    fn script(&mut self, size: usize) -> Script {
        let ops = (0..1 + self.below(12)).map(|_| self.op(size)).collect();
        let end = match self.below(12) {
            0 => End::Unreachable,
            1 => End::DivideByZero,
            2 => End::Spin,
            3 => End::Recurse,
            _ => End::Return,
        };
        (ops, end)
    }
}

#[derive(Default, Debug)]
struct Tally {
    calls: usize,
    returned: usize,
    canceled: usize,
    unreachable: usize,
    divided: usize,
    refused: usize,
    stack: usize,
    fuel: usize,
    /// Traps, and among them spent fuel, after a store above the header.
    partial: usize,
    starved: usize,
    lines: usize,
}

fn header(tick: u64) -> Snapshot {
    let mut bytes = [0; BOARD - HOT];
    bytes[..8].copy_from_slice(&tick.to_le_bytes());
    bytes[28..32].copy_from_slice(&(tick as u32).to_le_bytes());
    bytes[64..].fill(tick as u8);
    bytes
}

/// Runs one lowered guest `calls` times and compares each entry and exit with a fresh instance.
/// Returns the first difference, or None.
fn differ(link: &Linker<Host>, size: usize, code: &[u8], plan: &[(usize, u64, bool)], fault: Fault,
          page: &[u8; 4096], tally: &mut Tally, digest: &mut u64) -> Option<&'static str> {
    let module = Module::new(link.engine(), code).unwrap();
    let mut old = Live::new(link, &module, size, page, fault);
    // The committed blackboard, kept apart from both instances: only a call that returns and is not canceled changes it.
    let mut board = old.bytes()[BOARD..OUTPUT].to_vec();
    for (tick, &(variant, fuel, cancel)) in plan.iter().enumerate() {
        let head = header(tick as u64 + 1);
        tally.lines += old.reset(&head) / LINE_BYTES;
        let mut new = Live::new(link, &module, size, page, Fault::None);
        new.install(&head, &board);
        if old.bytes() != new.bytes() {
            return Some("memory after the reset");
        }
        if old.stack_pointer() != new.stack_pointer() {
            return Some("stack pointer after the reset");
        }
        assert!(old.bytes()[..HOT].iter().chain(&old.bytes()[OUTPUT..SCRATCH]).all(|b| *b == 0));
        let (a, b) = (old.invoke(variant, fuel, cancel), new.invoke(variant, fuel, cancel));
        if a != b {
            return Some("result, trap or fuel");
        }
        if !cancel && a.0.is_ok() {
            board.copy_from_slice(&new.bytes()[BOARD..OUTPUT]);
        } else if old.bytes()[BOARD..OUTPUT] != board || new.bytes()[BOARD..OUTPUT] != board {
            return Some("blackboard after a trapped or canceled call");
        }
        if old.bytes() != new.bytes() || old.stack_pointer() != new.stack_pointer() {
            return Some("memory after the call");
        }
        // No guest or host store may change the header, trap or not.
        assert_eq!(old.bytes()[HOT..BOARD], head);
        tally.calls += 1;
        tally.canceled += usize::from(cancel);
        match a.0 {
            Ok(_) => tally.returned += 1,
            Err(TrapCode::UnreachableCodeReached) => tally.unreachable += 1,
            Err(TrapCode::IntegerDivisionByZero) => tally.divided += 1,
            Err(TrapCode::MemoryOutOfBounds) => tally.refused += 1,
            Err(TrapCode::StackOverflow) => tally.stack += 1,
            Err(TrapCode::OutOfFuel) => tally.fuel += 1,
            Err(other) => panic!("unexpected trap {other:?}"),
        }
        if a.0.is_err() && (old.bytes()[OUTPUT..SCRATCH].iter().any(|b| *b != 0) || old.bytes()[SCRATCH..] != old.baseline) {
            tally.partial += 1;
            tally.starved += usize::from(a.0 == Err(TrapCode::OutOfFuel));
        }
        for word in [a.0.map_or_else(|t| t as u64, |v| v as u32 as u64 + 256), a.1] {
            *digest = (*digest ^ word).wrapping_mul(0x100_0000_01b3).rotate_left(17);
        }
    }
    None
}

fn generated(link: &Linker<Host>, page: &[u8; 4096]) {
    for (size, guests) in [(12_288, 400), (65_536, 400), (100_000, 300), (327_680, 300), (MAX_GUEST_MEM, 60)] {
        let (mut rng, mut tally, mut digest) = (Rng(0x9e37_79b9 + size as u64), Tally::default(), 0xcbf2_9ce4_8422_2325);
        for guest in 0..guests {
            let scripts: Vec<_> = (0..VARIANTS).map(|_| rng.script(size)).collect();
            admit(&module(size, &scripts, Build::Authored, Shape::default()), size).unwrap();
            let plan: Vec<_> = (0..12).map(|_| {
                let fuel = if rng.below(4) == 0 { rng.below(400) as u64 } else { ROOM };
                (rng.below(VARIANTS), fuel, rng.below(6) == 0)
            }).collect();
            let code = module(size, &scripts, Build::Lowered, Shape::default());
            let found = differ(link, size, &code, &plan, Fault::None, page, &mut tally, &mut digest);
            assert_eq!(found, None, "guest {guest} of {size} B: {scripts:?} {plan:?}");
        }
        let Tally { calls, returned, canceled, unreachable, divided, refused, stack, fuel, partial, starved, lines } = tally;
        assert!([returned, canceled, unreachable, divided, refused, stack, fuel, starved].iter().all(|n| *n >= 5));
        println!("generated {size} B: {guests} guests, {calls} calls equal to a fresh instance: {returned} returned, \
                  {unreachable} unreachable, {divided} division, {refused} refused address, {stack} stack, {fuel} fuel; \
                  {canceled} canceled, {partial} trapped after a store, {starved} of them without fuel; {lines} lines restored, digest {digest:016x}");
    }
}

/// Every width at every offset from -16 to +16 around the window, line and page edges.
fn edges(link: &Linker<Host>, page: &[u8; 4096]) {
    let size = 327_680;
    let (mut stores, mut refused) = (0, 0);
    let mut tally = Tally::default();
    for edge in [HOT, BOARD, OUTPUT, SCRATCH, SCRATCH + 64, 0x2000, COOKED, 0x10000, 0x20000, 0x30000, 0x40000, size] {
        for width in WIDTHS {
            for step in 0..=32 {
                let addr = (edge + step - 16) as u32;
                let scripts = [(vec![Op::Store { width, addr, offset: 0, value: u64::MAX }], End::Return),
                               (vec![Op::Store { width, addr, offset: 0, value: u64::MAX }], End::Unreachable)];
                let code = module(size, &scripts, Build::Lowered, Shape::default());
                let bad = (addr as usize) < BOARD || addr as usize + width > size;
                let before = tally.refused;
                let plan = [(0, ROOM, true), (1, ROOM, false), (0, ROOM, true)];
                assert_eq!(differ(link, size, &code, &plan, Fault::None, page, &mut tally, &mut 0), None);
                assert_eq!(tally.refused - before, if bad { 3 } else { 0 }, "{addr:#x} width {width}");
                stores += usize::from(!bad);
                refused += usize::from(bad);
            }
        }
    }
    // The sum of address and offset must not wrap at 32 bits. Wasmi refuses such a store too.
    assert_eq!(check(size, -16, 0x2010, 4, true), Err(TrapCode::MemoryOutOfBounds));
    // Bulk operations, reads and host functions have the same rules.
    let request = Op::Store { width: 8, addr: 0x2000, offset: 0, value: (64 << 32) | 16 };
    let view = |req: usize, dst: usize| Op::ReadView { req: req as u32, dst: dst as u32 };
    for op in [view(0x2000, HOT), view(0x2000, BOARD - 63), view(0x2000, HOT - 1), view(0x2000, size - 63), view(HOT - 1, 0x5000),
               Op::Store { width: 4, addr: u32::MAX - 15, offset: 0x2010, value: 7 },
               Op::Fill { dst: BOARD as u32 - 1, value: 7, len: 2 }, Op::Fill { dst: size as u32 - 1, value: 7, len: 2 },
               Op::Copy { dst: SCRATCH as u32, src: HOT as u32 - 1, len: 2 }, Op::Load { width: 4, addr: HOT as u32 - 1 },
               Op::Copy { dst: HOT as u32, src: SCRATCH as u32, len: 64 }, Op::Init { dst: HOT as u32 + 28, src: 0, len: 4 }] {
        let code = module(size, &[(vec![request, op], End::Return)], Build::Lowered, Shape::default());
        let before = tally.refused;
        assert_eq!(differ(link, size, &code, &[(0, ROOM, false); 2], Fault::None, page, &mut tally, &mut 0), None);
        assert_eq!(tally.refused - before, 2, "{op:?}");
        refused += 1;
    }
    println!("edges: {stores} stores of 1..16 B restored, {refused} accesses below 0x1000, in the header or past the end refused");
}

fn one_store() -> Op {
    Op::Store { width: 4, addr: 0x4000, offset: 0, value: 1 }
}

/// Each control must leak, and `admit` or the named host rule must close it.
fn controls(engine: &Engine, link: &Linker<Host>, page: &[u8; 4096]) {
    let size = 65_536;
    let run = |code: &[u8], plan: &[(usize, u64, bool)], fault| {
        differ(link, size, code, plan, fault, page, &mut Tally::default(), &mut 0)
    };
    let ab = [(0, ROOM, false), (1, ROOM, false)];
    let plain = Shape::default();
    let store = |addr: u32, width| vec![(vec![Op::Store { width, addr, offset: 0, value: u64::MAX }], End::Return)];
    let straddle = store(SCRATCH as u32 + 60, 16);
    let once = [(0, ROOM, false); 2];
    let view = vec![(vec![Op::Store { width: 8, addr: 0x2000, offset: 0, value: (64 << 32) | 16 },
                          Op::ReadView { req: 0x2000, dst: 0x5000 }], End::Return)];
    let pointer = vec![(vec![Op::SetSp(0x4000)], End::Unreachable), (vec![Op::ReadSp], End::Return)];
    let write = Op::Store { width: 8, addr: BOARD as u32, offset: 0, value: u64::MAX };
    let board = vec![(vec![write], End::Unreachable), (vec![write], End::Return)];
    let (trapped, canceled) = ([(0, ROOM, false)], [(1, ROOM, true)]);
    let kept = "blackboard after a trapped or canceled call";
    for (what, scripts, build, plan, fault, seen) in [
        ("blackboard kept after a trap", &board, Build::Lowered, &trapped[..], Fault::KeepBlackboard, kept),
        ("blackboard kept after a canceled call", &board, Build::Lowered, &canceled, Fault::KeepBlackboard, kept),
        ("stores without the lowering", &straddle, Build::Authored, &once, Fault::None, "memory after the reset"),
        ("only the first line of a store marked", &straddle, Build::Lowered, &once, Fault::FirstLineOnly, "memory after the reset"),
        ("host write not marked", &view, Build::Lowered, &once, Fault::HostWriteUnmarked, "memory after the reset"),
        ("stack pointer not restored after a trap", &pointer, Build::Lowered, &ab, Fault::KeepStackPointer, "stack pointer after the reset"),
    ] {
        let code = module(size, scripts, build, plain);
        assert_eq!(run(&code, plan, fault), Some(seen), "{what}");
        assert_eq!(run(&module(size, scripts, Build::Lowered, plain), plan, Fault::None), None, "{what}");
        println!("control leaks: {what} -> {seen}");
    }

    // Stock Wasmi has no read-only range: without the lowering the guest changes the header.
    let module_ = Module::new(engine, &module(size, &store(HOT as u32, 8), Build::Authored, plain)[..]).unwrap();
    let mut guest = Live::new(link, &module_, size, page, Fault::None);
    guest.reset(&header(1));
    guest.invoke(0, ROOM, false).0.unwrap();
    assert_eq!(guest.bytes()[HOT..HOT + 8], [0xff; 8]);
    guest.reset(&header(2));
    assert_eq!(guest.bytes()[HOT..BOARD], header(2));
    println!("control writes the header: a store without the lowering (the next reset refreshes it)");

    // State outside linear memory. The first call changes it, the second one shows it.
    let leaf = 3u8; // abi_read_view and the two checks come first in a lowered module
    let global = Shape { extra_global: true, ..plain };
    let grows = Shape { extra_pages: 1, ..plain };
    let set: &'static [u8] = Box::leak(vec![0x41, 0, 0xd2, leaf + 1, 0x26, 0].into());
    let fill: &'static [u8] = Box::leak(vec![0x41, 0, 0xd2, leaf + 1, 0x41, 1, 0xfc, 17, 0].into());
    let call: &[u8] = &[0x41, 0, 0x11, 2, 0];
    let init: &[u8] = &[0x41, 0, 0x41, 0, 0x41, 1, 0xfc, 12, 1, 0];
    let unread = Op::Init { dst: 0x5000, src: 0, len: 8 };
    for (what, shape, change, show, refused) in [
        ("mutable global", global, Op::Raw(&[0x41, 7, 0x24, 1], false), Op::Raw(&[0x23, 1], true), "mutable global 1"),
        ("table.set", plain, Op::Raw(set, false), Op::Raw(call, true), "TableSet"),
        ("table.fill", plain, Op::Raw(fill, false), Op::Raw(call, true), "TableFill"),
        ("table.copy", plain, Op::Raw(&[0x41, 0, 0x41, 1, 0x41, 1, 0xfc, 14, 0, 0], false), Op::Raw(call, true), "TableCopy"),
        ("table.init", plain, Op::Raw(init, false), Op::Raw(call, true), "TableInit"),
        ("table.grow", plain, Op::Raw(&[0xd0, 0x70, 0x41, 1, 0xfc, 15, 0, 0x1a], false), Op::Raw(&[0xfc, 16, 0], true), "TableGrow"),
        ("elem.drop", plain, Op::Raw(&[0xfc, 13, 1], false), Op::Raw(init, false), "ElemDrop"),
        ("data.drop", plain, Op::Raw(&[0xfc, 9, 2], false), unread, "DataDrop"),
        ("memory.grow with maximum above minimum", grows, Op::Raw(&[0x41, 1, 0x40, 0, 0x1a], false), Op::Raw(&[0x3f, 0], true),
         "memory is not one fixed Memory32"),
    ] {
        let scripts = [(vec![change], End::Return), (vec![show], End::Return)];
        // Wasmi with the design's configuration accepts the module, so only the scan can refuse it.
        let found = run(&module(size, &scripts, Build::Lowered, shape), &ab, Fault::None);
        assert!(found.is_some(), "{what} did not leak");
        let answer = admit(&module(size, &scripts, Build::Authored, shape), size).unwrap_err();
        assert_eq!(answer, refused);
        println!("control leaks: {what} -> {}; the scan refuses it: {answer}", found.unwrap());
    }
    // Wasmi accepts these modules too. The host could not restore such a pointer, and a guest without one is fine.
    let idle = vec![(vec![one_store()], End::Return)];
    let shaped = |shape| (module(size, &idle, Build::Authored, shape), module(size, &idle, Build::Lowered, shape));
    for (what, pointer) in [("immutable", Pointer::ImmutableI32), ("i64", Pointer::MutableI64)] {
        let (authored, _) = shaped(Shape { pointer, ..plain });
        Module::new(engine, &authored[..]).unwrap();
        let answer = admit(&authored, size).unwrap_err();
        assert_eq!(answer, format!("{SP} is not a mutable i32"));
        println!("control {what} {SP}: the scan refuses it: {answer}");
    }
    let (authored, lowered) = shaped(Shape { pointer: Pointer::Absent, ..plain });
    assert_eq!((admit(&authored, size), run(&lowered, &once, Fault::None)), (Ok(()), None));

    // Wasmi computes a data offset such as 0x3000 - 0x2f00. The bytes land in the null page and stay there.
    for (what, offset, at, refused) in [
        ("0x3000 - 0x2f00", &[0x41, 0x80, 0xe0, 0, 0x41, 0x80, 0xde, 0, 0x6b][..], 0x100, "data offset is not one i32.const"),
        ("0x3000 - 0x1f80", &[0x41, 0x80, 0xe0, 0, 0x41, 0x80, 0xbf, 0, 0x6b], BOARD, "data offset is not one i32.const"),
        ("0x100", &[0x41, 0x80, 2], 0x100, "active data below 0x3000 or past the end"),
    ] {
        let (authored, lowered) = shaped(Shape { extra_data: Some(offset), ..plain });
        let mut guest = Live::new(link, &Module::new(engine, &lowered[..]).unwrap(), size, page, Fault::None);
        guest.reset(&header(1));
        assert_eq!(guest.bytes()[at..at + 4], [0xee; 4], "{what}");
        assert_eq!(admit(&authored, size).unwrap_err(), refused);
        println!("control writes {at:#x}: active data at {what}, still there after the reset; the scan refuses it: {refused}");
    }

    // With minimum = maximum, memory.grow answers -1 (or the size for 0 pages) and changes nothing.
    let grow = |pages: u8| {
        let code: &'static [u8] = Box::leak(vec![0x41, pages, 0x40, 0].into());
        vec![Op::Raw(code, true), Op::Raw(&[0x3f, 0], true)]
    };
    let grow = [(grow(1), End::Return), (grow(0), End::Unreachable)];
    assert_eq!(admit(&module(size, &grow, Build::Authored, plain), size), Ok(()));
    let code = module(size, &grow, Build::Lowered, plain);
    assert_eq!(run(&code, &[(0, ROOM, false), (1, ROOM, false), (0, ROOM, false)], Fault::None), None);
    let mut guest = Live::new(link, &Module::new(engine, &code[..]).unwrap(), size, page, Fault::None);
    assert_eq!(guest.invoke(0, ROOM, false).0, Ok(-31 + 1)); // -1, then one page
    println!("memory.grow in a fixed memory: answers -1 and keeps no state, so the scan admits it");

    // A passive segment that nobody drops holds no state, and an author cannot import the barrier.
    let reads = [(vec![unread], End::Return), (vec![unread], End::Unreachable)];
    assert_eq!(run(&module(size, &reads, Build::Lowered, plain), &ab, Fault::None), None);
    assert_eq!(admit(&module(size, &reads, Build::Lowered, plain), size).unwrap_err(), "import sapphire_barrier.load");

    // Lazy translation charges the first caller, so the price of a call depends on the past.
    let spent = |mode| {
        let mut cfg = config();
        cfg.compilation_mode(mode);
        let engine = Engine::new(&cfg);
        let link = linker(&engine);
        let module = Module::new(&engine, &module(size, &straddle, Build::Lowered, plain)[..]).unwrap();
        let mut guest = Live::new(&link, &module, size, page, Fault::None);
        [guest.invoke(0, ROOM, false).1, guest.invoke(0, ROOM, false).1]
    };
    let (eager, lazy) = (spent(CompilationMode::Eager), spent(CompilationMode::LazyTranslation));
    assert!(eager[0] == eager[1] && lazy[0] > lazy[1] && lazy[1] == eager[1]);
    println!("fuel of two equal calls: eager {eager:?}, lazy translation {lazy:?}");
}

/// Page sizes and the module limits of the design, asked of Wasmi itself.
fn memory_types(engine: &Engine) {
    let memory = |flags: u8, min: usize, max: usize, log2: Option<u8>| {
        let mut m = b"\0asm\x01\0\0\0".to_vec();
        let mut row = vec![1, flags];
        leb(&mut row, min);
        leb(&mut row, max);
        row.extend(log2);
        section(&mut m, 5, &row);
        section(&mut m, 7, b"\x01\x06memory\x02\x00");
        m
    };
    let open = |engine: &Engine, bytes: &[u8]| -> Result<(u64, usize), Error> {
        let module = Module::new(engine, bytes)?;
        let mut store = Store::new(engine, ());
        let instance = Linker::new(engine).instantiate_and_start(&mut store, &module)?;
        let memory = instance.get_memory(&store, "memory").unwrap();
        assert!(memory.grow(&mut store, 1).is_err(), "a fixed memory cannot grow");
        Ok((memory.size(&store), memory.data_size(&store)))
    };
    assert_eq!(open(engine, &memory(1, 5, 5, None)).unwrap(), (5, 327_680));
    assert_eq!(open(engine, &memory(9, 5, 5, Some(16))).unwrap(), (5, 327_680));
    assert_eq!(open(engine, &memory(9, 12_288, 12_288, Some(0))).unwrap(), (12_288, 12_288));
    let refused = (0..=63).filter(|log2| open(engine, &memory(9, 1, 1, Some(*log2))).is_err()).count();
    assert_eq!(refused, 62);
    let mut cfg = config();
    cfg.wasm_custom_page_sizes(false);
    assert!(open(&Engine::new(&cfg), &memory(9, 12_288, 12_288, Some(0))).is_err());
    assert!(open(engine, &memory(3, 1, 1, None)).is_err(), "shared memory");
    assert!(open(engine, &memory(5, 1, 1, None)).is_err(), "Memory64");
    let mut two = b"\0asm\x01\0\0\0".to_vec();
    section(&mut two, 5, &[2, 1, 1, 1, 1, 1, 1]);
    assert!(Module::new(engine, &two[..]).is_err(), "second memory");
    let mut start = b"\0asm\x01\0\0\0".to_vec();
    section(&mut start, 1, &[1, 0x60, 0, 0]);
    section(&mut start, 3, &[1, 0]);
    section(&mut start, 8, &[0]);
    section(&mut start, 10, &[1, 2, 0, 0x0b]);
    let linked = Module::new(engine, &start[..])
        .and_then(|module| Linker::new(engine).instantiate_and_start(&mut Store::new(engine, ()), &module));
    assert!(linked.is_err(), "start function");
    println!("memory: 5 standard pages = 327680 B, 12288 one-byte pages, page_size_log2 1..=15 and 17..=63 refused");
    println!("refused by the configuration: growth of a fixed memory, Memory64, shared memory, a second memory, a start function");
}

/// What a store costs in fuel and code with the check, and that a warm entry, a trap and a reset never allocate.
fn costs(link: &Linker<Host>, page: &[u8; 4096]) {
    let size = 327_680;
    let price = |ops: Vec<Op>, build| {
        let module = Module::new(link.engine(), &module(size, &[(ops, End::Return)], build, Shape::default())[..]).unwrap();
        Live::new(link, &module, size, page, Fault::None).invoke(0, ROOM, false).1
    };
    let one = one_store();
    let fill = |len| Op::Fill { dst: 0x4000, value: 1, len };
    let extra = |op, build| price(vec![op, op], build) - price(vec![op], build);
    println!("fuel: i32 store {} stock, {} checked; memory.fill of 63, 64, 128 and 4096 B {:?} stock",
             extra(one, Build::Authored), extra(one, Build::Lowered),
             [63, 64, 128, 4096].map(|len| extra(fill(len), Build::Authored)));

    // Wasmi's own code for 1,000 more stores, as requested bytes that stay after compilation
    let code = |count: usize, build| {
        let bytes = module(size, &[(vec![one; count], End::Return)], build, Shape::default());
        let before = meter::begin();
        let module = Module::new(link.engine(), &bytes[..]).unwrap();
        (bytes.len(), meter::sample().since(before).live, module).1
    };
    let kept = [Build::Authored, Build::Lowered].map(|build| (code(2_000, build) - code(1_000, build)) / 1_000);
    println!("code: {} B kept per i32 store stock, {} B checked", kept[0], kept[1]);

    let scripts = [
        (vec![one, fill(4096), Op::Store { width: 16, addr: 0x4ffc, offset: 0, value: 3 }], End::Return),
        (vec![one, Op::Store { width: 8, addr: 0x2000, offset: 0, value: (64 << 32) | 16 },
              Op::ReadView { req: 0x2000, dst: 0x5000 }], End::Unreachable),
        (vec![one, Op::Store { width: 8, addr: HOT as u32, offset: 0, value: 1 }], End::Return),
        (vec![one], End::Spin),
    ];
    let module = Module::new(link.engine(), &module(size, &scripts, Build::Lowered, Shape::default())[..]).unwrap();
    let mut guest = Live::new(link, &module, size, page, Fault::None);
    let pass = |guest: &mut Live| (0..VARIANTS).for_each(|variant| {
        guest.reset(&header(9));
        let _ = black_box(guest.invoke(variant, 900, false));
    });
    pass(&mut guest);
    let before = meter::begin();
    (0..1024).for_each(|_| pass(&mut guest));
    assert_eq!(meter::sample(), before);
    println!("allocation: 0 requests in 4096 warm entries with returns, traps, refused stores, spent fuel and resets");
}

pub(super) fn run(engine: &Engine) {
    let page: [u8; 4096] = std::array::from_fn(|i| (i * 31 + 7) as u8);
    let link = linker(engine);
    let bits = |words: usize, sum: usize| (words + sum) * 8;
    println!("bitmaps: {} B for 320 KiB, {} B for 4 MiB", bits(LINE_WORDS_ML, LINE_SUM_ML), bits(LINE_WORDS_4M, LINE_SUM_4M));
    memory_types(engine);
    generated(&link, &page);
    edges(&link, &page);
    controls(engine, &link, &page);
    costs(&link, &page);
    println!("PASS  A reset guest equals a fresh one");
}
