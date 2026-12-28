//! A small Stage-A lowering for the lab. It rewrites the code section of a guest and keeps every other section.
//! It is not the production rewriter: no bulk memory, no SIMD lanes, no tables, one memory. It panics on a guest that
//! it cannot lower.
use std::collections::HashMap;
use wasmparser::{FuncValidatorAllocations, Operator, Parser, Payload, ValidPayload, Validator, WasmFeatures};

pub const LOAD_FLOOR: u32 = 0x1000;
pub const STORE_FLOOR: u32 = 0x1080;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Form {
    Stock,
    /// One host call per access with address, offset and width.
    HostCall,
    /// Address bias only: Wasmi's own length check traps an address below the floor. No line marks.
    Bias,
    /// Bias plus one inline mark per store in the closed page.
    BiasMark,
    /// One bias and one mark for all accesses of a basic block that share a base local.
    Range,
}

#[derive(Default, Debug, Clone, Copy)]
pub struct Stats { pub loads: usize, pub stores: usize, pub fixed: usize, pub checks: usize, pub marks: usize, pub calls: usize, pub code: usize, pub largest: usize, pub funcs: usize }

pub fn leb(out: &mut Vec<u8>, mut x: u64) { loop { let b = (x & 127) as u8; x >>= 7; if x == 0 { return out.push(b); } out.push(b | 128); } }
pub fn sleb(out: &mut Vec<u8>, mut x: i64) { loop { let b = (x & 127) as u8; x >>= 7; if (x == 0 && b & 64 == 0) || (x == -1 && b & 64 != 0) { return out.push(b); } out.push(b | 128); } }
fn i32c(out: &mut Vec<u8>, x: u32) { out.push(0x41); sleb(out, i64::from(x as i32)); }
fn get(out: &mut Vec<u8>, l: u32) { out.push(0x20); leb(out, l.into()); }
fn tee(out: &mut Vec<u8>, l: u32) { out.push(0x22); leb(out, l.into()); }

#[derive(Clone, Copy)]
struct Access { store: bool, width: u32, offset: u32 }

fn access(op: &Operator) -> Option<Access> {
    use Operator::*;
    let (store, width, m) = match op {
        I32Load { memarg } | F32Load { memarg } | I64Load32S { memarg } | I64Load32U { memarg } => (false, 4, memarg),
        I64Load { memarg } | F64Load { memarg } => (false, 8, memarg),
        I32Load8S { memarg } | I32Load8U { memarg } | I64Load8S { memarg } | I64Load8U { memarg } => (false, 1, memarg),
        I32Load16S { memarg } | I32Load16U { memarg } | I64Load16S { memarg } | I64Load16U { memarg } => (false, 2, memarg),
        I32Store { memarg } | F32Store { memarg } | I64Store32 { memarg } => (true, 4, memarg),
        I64Store { memarg } | F64Store { memarg } => (true, 8, memarg),
        I32Store8 { memarg } | I64Store8 { memarg } => (true, 1, memarg),
        I32Store16 { memarg } | I64Store16 { memarg } => (true, 2, memarg),
        _ => return None,
    };
    Some(Access { store, width, offset: m.offset as u32 })
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Base { Local(u32, u32), Fixed(u32), Other }

/// log2 of the line that one mark byte covers: 6 up to 4,088 lines, more for a larger memory.
pub static LINE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(6);
fn line_log2() -> u32 { LINE.load(std::sync::atomic::Ordering::Relaxed) }

/// Bytes that mark the lines of [address + offset, address + offset + span) where `address` is on the stack.
fn mark(out: &mut Vec<u8>, offset: u32, span: u32) {
    let (log2, line) = (line_log2(), 1 << line_log2());
    let lines = 1 + (line - 1 + offset % line + span - 1) / line;
    i32c(out, log2);
    out.push(0x76); // i32.shr_u
    match lines {
        1 => { i32c(out, 1); out.extend([0x3a, 0]); }
        2 => { i32c(out, 0x0101); out.extend([0x3b, 0]); }
        3 | 4 => { i32c(out, 0x0101_0101); out.extend([0x36, 0]); }
        5..=8 => { out.push(0x42); sleb(out, 0x0101_0101_0101_0101); out.extend([0x37, 0]); }
        _ => panic!("span"),
    }
    leb(out, (offset / line).into());
}

pub fn lower(bytes: &[u8], form: Form) -> (Vec<u8>, Stats) {
    let mut stats = Stats::default();
    let mut validator = Validator::new_with_features(WasmFeatures::default() | WasmFeatures::CUSTOM_PAGE_SIZES);
    let mut allocs = Some(FuncValidatorAllocations::default());
    let mut bodies: Vec<Vec<u8>> = Vec::new();
    let mut params: Vec<u32> = Vec::new();
    let mut types: Vec<u32> = Vec::new();
    let mut imported = 0u32;
    let mut index = 0;
    let shift = if form == Form::HostCall { 2 } else { 0 };
    for payload in Parser::new(0).parse_all(bytes) {
        let payload = payload.unwrap();
        match &payload {
            Payload::TypeSection(r) => for t in r.clone().into_iter_err_on_gc_types() { params.push(t.unwrap().params().len() as u32); },
            Payload::ImportSection(r) => imported = r.count(),
            Payload::FunctionSection(r) => for t in r.clone() { types.push(t.unwrap()); },
            Payload::CodeSectionStart { range, .. } => stats.code = range.len(),
            _ => {}
        }
        if let ValidPayload::Func(to_validate, body) = validator.payload(&payload).unwrap() {
            let mut func = to_validate.into_validator(allocs.take().unwrap());
            let locals_reader = body.get_locals_reader().unwrap();
            let mut decl = Vec::new();
            let mut count = params[types[index] as usize];
            for l in locals_reader { let (n, ty) = l.unwrap(); decl.push((n, ty)); count += n; }
            { let mut r = body.get_binary_reader(); func.read_locals(&mut r).unwrap(); }
            // Pass 1: where each address came from
            let mut ops = Vec::new();
            let mut reader = body.get_operators_reader().unwrap();
            while !reader.eof() { let (op, at) = reader.read_with_offset().unwrap(); ops.push((op, at)); }
            let end = body.range().end;
            let mut stack: Vec<usize> = Vec::new();
            let mut version: HashMap<u32, u32> = HashMap::new();
            let mut region = 0u32;
            struct Row { op: usize, depth: u32, made: usize, base: Base, region: u32, a: Access }
            let mut rows: Vec<Row> = Vec::new();
            let mut made_version = vec![0u32; ops.len()];
            for (i, (op, at)) in ops.iter().enumerate() {
                let (pops, pushes) = op.operator_arity(&func.visitor(*at)).unwrap();
                if let Some(a) = access(op) {
                    let depth = if a.store { 2 } else { 1 };
                    let made = stack.len().checked_sub(depth).map(|k| stack[k]);
                    let made = made.expect("reachable access");
                    let base = match ops[made].0 {
                        Operator::LocalGet { local_index: l } | Operator::LocalTee { local_index: l } => {
                            if version.get(&l).copied().unwrap_or(0) == made_version[made] { Base::Local(l, made_version[made]) } else { Base::Other }
                        }
                        Operator::I32Const { value } => Base::Fixed(value as u32),
                        _ => Base::Other,
                    };
                    rows.push(Row { op: i, depth: (stack.len() - depth) as u32, made, base, region, a });
                }
                match op {
                    Operator::LocalSet { local_index } | Operator::LocalTee { local_index } => *version.entry(*local_index).or_insert(0) += 1,
                    Operator::Loop { .. } => { for l in 0..count { *version.entry(l).or_insert(0) += 1; } region += 1; }
                    Operator::Else | Operator::End => { for l in 0..count { *version.entry(l).or_insert(0) += 1; } region += 1; }
                    Operator::Block { .. } | Operator::If { .. } | Operator::Br { .. } | Operator::BrIf { .. } | Operator::BrTable { .. }
                    | Operator::Return | Operator::Unreachable | Operator::Call { .. } | Operator::CallIndirect { .. } => region += 1,
                    Operator::MemoryFill { .. } | Operator::MemoryCopy { .. } | Operator::MemoryInit { .. } => panic!("bulk memory is not in the lab"),
                    _ => {}
                }
                if let Operator::LocalGet { local_index: l } | Operator::LocalTee { local_index: l } = op {
                    made_version[i] = version.get(l).copied().unwrap_or(0);
                }
                let left = stack.len().saturating_sub(pops as usize);
                stack.truncate(left);
                for _ in 0..pushes { stack.push(i); }
                func.op(*at, op).unwrap();
            }
            allocs = Some(func.into_allocations());
            // Pass 2: insertions
            let raw = |i: usize| -> Vec<u8> { let to = ops.get(i + 1).map_or(end, |o| o.1); bytes[ops[i].1..to].to_vec() };
            let mut piece: Vec<Vec<u8>> = (0..ops.len()).map(raw).collect();
            let mut after: Vec<Vec<u8>> = vec![Vec::new(); ops.len()];
            for (i, (op, _)) in ops.iter().enumerate() {
                if let Operator::Call { function_index } = op {
                    if *function_index >= imported { let mut b = vec![0x10]; leb(&mut b, u64::from(function_index + shift)); piece[i] = b; }
                }
            }
            let mut extra: Vec<u8> = Vec::new(); // types of new locals
            let mut low: HashMap<(u32, u32), u32> = HashMap::new(); // proven lower bound of a local
            let mut seen: HashMap<(u32, u32), Vec<(u32, u32)>> = HashMap::new(); // marked spans of a local
            for r in 0..rows.len() {
                let Row { op, depth, made, base, region, a } = rows[r];
                if a.store { stats.stores += 1 } else { stats.loads += 1 }
                if form == Form::Stock { continue; }
                let floor = if a.store { STORE_FLOOR } else { LOAD_FLOOR };
                if let Base::Fixed(at) = base {
                    let at = u64::from(at) + u64::from(a.offset);
                    assert!(at >= floor.into() && at + u64::from(a.width) <= 65536, "refused at load");
                    stats.fixed += 1;
                    continue; // the span is known at load, so the warm reset always restores it
                }
                if form == Form::HostCall {
                    let t = count + depth; if extra.len() <= depth as usize { extra.resize(depth as usize + 1, 0x7f); }
                    tee(&mut after[made], t);
                    get(&mut after[made], t); i32c(&mut after[made], a.offset); i32c(&mut after[made], a.width);
                    after[made].push(0x10); leb(&mut after[made], u64::from(imported + a.store as u32));
                    stats.calls += 1;
                    continue;
                }
                let grouped = form == Form::Range;
                let key = if let Base::Local(l, v) = base { Some((l, v)) } else { None };
                let own = floor.saturating_sub(a.offset);
                let proven = grouped && key.is_some_and(|k| low.get(&k).copied().unwrap_or(0) >= own);
                let mut biased = 0;
                if own > 0 && !proven {
                    let mut need = own;
                    if grouped && key.is_some() {
                        for o in &rows[r..] { if o.region == region && o.base == base {
                            need = need.max((if o.a.store { STORE_FLOOR } else { LOAD_FLOOR }).saturating_sub(o.a.offset)); } }
                        low.insert(key.unwrap(), need);
                    }
                    biased = need;
                    i32c(&mut after[made], need);
                    after[made].push(0x6b); // i32.sub
                    stats.checks += 1;
                    // same opcode, new offset
                    let old = &piece[op];
                    let mut b = old[..2].to_vec(); // opcode and alignment
                    leb(&mut b, u64::from(a.offset + need));
                    piece[op] = b;
                }
                if !a.store || form == Form::Bias { continue; }
                if let (true, Some(k)) = (grouped, key) {
                    let have = seen.entry(k).or_default();
                    if have.iter().any(|(x, y)| *x <= a.offset && a.offset + a.width <= *y) { continue; }
                    // the widest span from this store on that one mark covers
                    let (mut lo, mut hi) = (a.offset, a.offset + a.width);
                    for o in &rows[r + 1..] { if o.region == region && o.base == base && o.a.store {
                        let (x, y) = (lo.min(o.a.offset), hi.max(o.a.offset + o.a.width));
                        let line = 1 << line_log2(); if x % line + (y - x) <= line * 7 { (lo, hi) = (x, y); } } }
                    have.push((lo, hi));
                    get(&mut after[op], k.0);
                    mark(&mut after[op], lo, hi - lo);
                } else {
                    let t = count + depth; if extra.len() <= depth as usize { extra.resize(depth as usize + 1, 0x7f); }
                    tee(&mut after[made], t);
                    get(&mut after[op], t);
                    mark(&mut after[op], a.offset + biased, a.width);
                }
                stats.marks += 1;
            }
            let mut out = Vec::new();
            let groups = decl.len() + usize::from(!extra.is_empty());
            leb(&mut out, groups as u64);
            for (n, ty) in &decl { leb(&mut out, u64::from(*n)); out.push(match ty { wasmparser::ValType::I32 => 0x7f, wasmparser::ValType::I64 => 0x7e, wasmparser::ValType::F32 => 0x7d, _ => 0x7c }); }
            if !extra.is_empty() { leb(&mut out, extra.len() as u64); out.push(0x7f); }
            for i in 0..ops.len() { out.extend(&piece[i]); out.extend(&after[i]); }
            stats.largest = stats.largest.max(out.len()); stats.funcs += 1;
            bodies.push(out);
            index += 1;
        }
    }
    // Reassemble
    let mut out = bytes[..8].to_vec();
    let mut at = 8;
    let read = |at: &mut usize| { let mut x = 0u64; let mut s = 0; loop { let b = bytes[*at]; *at += 1; x |= u64::from(b & 127) << s; s += 7; if b & 128 == 0 { return x as usize; } } };
    let mut types_total = 0;
    while at < bytes.len() {
        let id = bytes[at]; at += 1;
        let len = read(&mut at);
        let body = &bytes[at..at + len];
        at += len;
        let mut b = Vec::new();
        match id {
            1 if shift > 0 => { let mut p = 0; let n = { let mut q = at - len; let v = read(&mut q); p += q - (at - len); v }; types_total = n; leb(&mut b, n as u64 + 1); b.extend(&body[p..]); b.extend([0x60, 3, 0x7f, 0x7f, 0x7f, 0]); }
            2 if shift > 0 => { let mut q = at - len; let n = read(&mut q); leb(&mut b, n as u64 + 2); b.extend(&bytes[q..at]);
                for f in ["load", "store"] { b.push(16); b.extend(b"sapphire_barrier"); b.push(f.len() as u8); b.extend(f.as_bytes()); b.push(0); leb(&mut b, types_total as u64); } }
            7 if shift > 0 => { let mut q = at - len; let n = read(&mut q); leb(&mut b, n as u64);
                for _ in 0..n { let l = read(&mut q); leb(&mut b, l as u64); b.extend(&bytes[q..q + l]); q += l; let kind = bytes[q]; q += 1; let ix = read(&mut q); b.push(kind); leb(&mut b, (ix as u32 + if kind == 0 { shift } else { 0 }).into()); } }
            3 if shift > 0 && imported == 0 => {
                let mut i = vec![2u8];
                for f in ["load", "store"] { i.push(16); i.extend(b"sapphire_barrier"); i.push(f.len() as u8); i.extend(f.as_bytes()); i.push(0); leb(&mut i, types_total as u64); }
                out.push(2); leb(&mut out, i.len() as u64); out.extend(i);
                b.extend(body);
            }
            10 => { leb(&mut b, bodies.len() as u64); for f in &bodies { leb(&mut b, f.len() as u64); b.extend(f); } }
            _ => b.extend(body),
        }
        out.push(id); leb(&mut out, b.len() as u64); out.extend(b);
    }
    (out, stats)
}

pub fn code_len(bytes: &[u8]) -> usize {
    Parser::new(0).parse_all(bytes).find_map(|p| match p.unwrap() { Payload::CodeSectionStart { range, .. } => Some(range.len()), _ => None }).unwrap()
}
