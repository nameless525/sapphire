//! Reads a compiled chunk and says what it does that a replay can't survive, so the rules hold on the
//! bytes that run and not on what a compiler promised. Written against Luau 0.740's `lvmload.cpp`,
//! bytecode versions 9 to 14: anything it can't read is refused, so a Luau upgrade that moves the format
//! fails here rather than letting a chunk through unread.

/// Luau's opcodes this reads, from `Bytecode.h`'s `LuauOpcode`.
mod op {
    pub const GETGLOBAL: u8 = 7;
    pub const SETGLOBAL: u8 = 8;
    pub const LOADN: u8 = 4;
    pub const LOADK: u8 = 5;
    pub const SETUPVAL: u8 = 10;
    pub const GETIMPORT: u8 = 12;
    pub const GETTABLEKS: u8 = 15;
    pub const SETTABLEKS: u8 = 16;
    pub const NAMECALL: u8 = 20;
    pub const ADD: u8 = 33;
    pub const DIV: u8 = 36;
    pub const MOD: u8 = 37;
    pub const POW: u8 = 38;
    pub const MODK: u8 = 43;
    pub const POWK: u8 = 44;
    pub const MINUS: u8 = 51;
    pub const IDIV: u8 = 81;
    pub const NEWTABLE: u8 = 53;
    pub const SETLIST: u8 = 55;
    pub const FORGLOOP: u8 = 58;
    pub const FASTCALL3: u8 = 60;
    pub const LOADKX: u8 = 66;
    pub const FASTCALL: u8 = 68;
    pub const FASTCALL1: u8 = 73;
    pub const FASTCALL2: u8 = 74;
    pub const FASTCALL2K: u8 = 75;
    pub const FORGPREP: u8 = 76;
    pub const CONCAT: u8 = 49;
    pub const NEWCLASS: u8 = 90;
    pub const LAST: u8 = 90;
}

/// Whether an instruction has a second word: `getOpLength` in `BytecodeUtils.h`.
const fn has_aux(opcode: u8) -> bool {
    matches!(
        opcode,
        op::GETGLOBAL
            | op::SETGLOBAL
            | op::GETIMPORT
            | op::GETTABLEKS
            | op::SETTABLEKS
            | op::NAMECALL
            | 27..=32 // the JUMPIF comparisons
            | op::NEWTABLE
            | op::SETLIST
            | op::FORGLOOP
            | op::LOADKX
            | op::FASTCALL2
            | op::FASTCALL2K
            | op::FASTCALL3
            | 77..=80 // JUMPXEQK*
            | 83..=88 // user data, classes, call feedback
            | op::NEWCLASS
    )
}

/// Library calls a chunk may make with no global lookup, by `LuauBuiltinFunction` number. Everything else
/// in that list goes to the C library or hands a script something the allowlist took away, and FASTCALL
/// reaches it even when the global is gone.
const fn builtin_allowed(id: u8) -> bool {
    matches!(
        id,
        1 // assert
            | 2 // math.abs
            | 7 // math.ceil
            | 10 // math.deg
            | 12 // math.floor
            | 18 | 19 // math.max, math.min
            | 22 // math.rad
            | 25 // math.sqrt
            | 28..=39 // bit32
            | 40 // type
            | 43 // string.len
            | 44 // typeof
            | 45 // string.sub
            | 46..=48 // math.clamp, sign, round
            | 49..=51 // rawset, rawget, rawequal
            | 52 // table.insert, whose builtin is the append alone
            | 54 // vector.create
            | 55 | 56 // bit32.countlz, countrz
            | 57 // select
            | 58 // rawlen
            | 59 // bit32.extract
            | 64 // bit32.byteswap
            | 78..=90 // vector's operations and math.lerp: arithmetic and sqrt
            | 91..=93 // math.isnan, isinf, isfinite
    )
}

/// Names of removed builtins recognized by the pinned compiler, in LuauBuiltinFunction order.
fn refused_builtin(id: u8) -> Option<&'static str> {
    Some(match id {
        3 => "math.acos",
        4 => "math.asin",
        5 => "math.atan2",
        6 => "math.atan",
        8 => "math.cosh",
        9 => "math.cos",
        11 => "math.exp",
        13 => "math.fmod",
        14 => "math.frexp",
        15 => "math.ldexp",
        16 => "math.log10",
        17 => "math.log",
        20 => "math.modf",
        21 => "math.pow",
        23 => "math.sinh",
        24 => "math.sin",
        26 => "math.tanh",
        27 => "math.tan",
        41 => "string.byte",
        42 => "string.char",
        53 => "table.unpack",
        60 => "getmetatable",
        61 => "setmetatable",
        62 => "tonumber",
        63 => "tostring",
        65 => "buffer.readi8",
        66 => "buffer.readu8",
        67 => "buffer.writeu8",
        68 => "buffer.readi16",
        69 => "buffer.readu16",
        70 => "buffer.writeu16",
        71 => "buffer.readi32",
        72 => "buffer.readu32",
        73 => "buffer.writeu32",
        74 => "buffer.readf32",
        75 => "buffer.writef32",
        76 => "buffer.readf64",
        77 => "buffer.writef64",
        131 => "buffer.readinteger",
        132 => "buffer.writeinteger",
        _ => return None,
    })
}

/// Which rules these are, which what's baked into a build records. Raise it when a chunk that passed may now
/// be refused, or the other way round, and bake again.
pub const SCAN_VERSION: u32 = 1;

/// The longest string a chunk may spell, which is the longest a VM can hold: see [`Findings::concats`].
pub const MAX_STRING: usize = 1024;

/// What's in a chunk that the rules speak to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Findings {
    /// `POW` by a run-time exponent, which calls C's `pow`.
    pub pow: u32,
    /// `POWK` by a constant other than 2, 3 and 0.5, the three the VM works out exactly.
    pub pow_constants: Vec<f64>,
    /// `POW` and `MOD` of what were constant expressions when their registers were loaded: what a compiler
    /// above level 0 may work out on the host, in C. Seen only in level 0's bytes, where nothing's been
    /// folded. A local that's assigned again counts here too, though no compiler folds it.
    pub folded: u32,
    /// Every `^` and `%` left for the VM, by a register or a constant.
    pub powers_and_remainders: u32,
    /// `POW` by a literal, at level 0, where a literal exponent is a `POW` too: what it'd be above it.
    pub pow_literals: Vec<f64>,
    /// Library calls by `FASTCALL` outside the allowed ones, as `LuauBuiltinFunction` numbers.
    pub fastcalls: Vec<u8>,
    /// Library calls by `FASTCALL` of any kind, the allowed ones too.
    pub fastcalls_all: Vec<u8>,
    /// `FORGPREP`: a loop over a bare table's hash part, or through an iterator picked at run time.
    pub generic_for: u32,
    /// `SETGLOBAL`: the environment is read-only, so this can only fail.
    pub global_writes: u32,
    /// `SETUPVAL`: a closure writing a local it shares, so state across hooks if that's a chunk's local.
    pub upvalue_writes: u32,
    /// `CONCAT`: the one way left to build a long string, which a loop could then copy or compare far
    /// past what the budget, which counts interrupts and not bytes, can see.
    pub concats: u32,
    /// The longest string a chunk spells.
    pub longest_string: usize,
    /// Instructions read, across every function.
    pub instructions: u32,
    /// Every number in a constant table, by its bits: what a compiler left of what it folded.
    pub numbers: Vec<u64>,
    /// A non-finite scalar or vector component refused by the cook policy.
    pub nonfinite_constants: bool,
}

impl Findings {
    /// The first rule this chunk breaks, read from its bytes as they ship.
    #[must_use]
    pub fn violation(&self) -> Option<String> {
        if self.nonfinite_constants {
            return Some("a baked numeric constant must be finite".to_owned());
        }
        if self.pow > 0 {
            return Some("`^` by anything but the literals 2, 3 and 0.5 reaches the C library".to_owned());
        }
        // These bytes hold a literal exponent as a `POWK`, so a `POW` here is by a local that changes. What
        // it was loaded with says nothing of what it is by then, as when a loop comes round.
        if !self.pow_literals.is_empty() {
            return Some(
                "`^` by a local that changes reaches the C library, whatever it's set to".to_owned(),
            );
        }
        if let Some(constant) = self.pow_constants.first() {
            return Some(format!("`^ {constant}` reaches the C library: only 2, 3 and 0.5 are exact"));
        }
        if let Some(id) = self.fastcalls.first() {
            let name = refused_builtin(*id).map_or_else(String::new, |name| format!(" ({name})"));
            return Some(format!("builtin {id}{name} isn't on the allowlist"));
        }
        if self.generic_for > 0 {
            return Some("`for .. in` needs `ipairs` or `pairs`: a bare table walks its hash".to_owned());
        }
        if self.concats > 0 {
            return Some("`..` builds strings a budget can't bound: hooks trade in numbers".to_owned());
        }
        if self.longest_string > MAX_STRING {
            return Some(format!("a string of {} bytes: {MAX_STRING} is the most", self.longest_string));
        }
        if self.global_writes > 0 {
            return Some("a global write: the environment is read-only".to_owned());
        }
        if self.upvalue_writes > 0 {
            return Some(
                "a write to an outer local: nothing may last between hooks but the board".to_owned(),
            );
        }
        None
    }

    /// The first rule this chunk breaks, read from its bytes at level 0, before folding hides it: there
    /// a `^` is always a `POW` with its exponent in a register, so what loaded that register says.
    /// `shipped` is what the same source came to at the level it ships at: a `^` or `%` gone from it was
    /// folded, or was in code that never runs.
    #[must_use]
    pub fn violation_unfolded(&self, shipped: &Self) -> Option<String> {
        if self.folded > 0 && shipped.powers_and_remainders < self.powers_and_remainders {
            return Some(
                "the host folds `^` or `%` of two literals or constant expressions at compile time"
                    .to_owned(),
            );
        }
        if let Some(constant) = self.pow_literals.iter().find(|k| !exact_power(**k)) {
            return Some(format!("`^ {constant}` reaches the C library: only 2, 3 and 0.5 are exact"));
        }
        if self.pow > 0 {
            return Some("`^` by anything but the literals 2, 3 and 0.5 reaches the C library".to_owned());
        }
        None
    }
}

/// The exponents the VM works out with no C library.
fn exact_power(exponent: f64) -> bool {
    exponent == 2.0 || exponent == 3.0 || exponent == 0.5
}

/// A level-zero arithmetic expression, before the compiler folds it. Keep provenance
/// without evaluating arithmetic on the host. Variables and upvalues remain opaque.
#[derive(Clone, Copy)]
enum Operand {
    Unknown,
    Literal(f64),
    Arithmetic,
}

impl Operand {
    fn constant(self) -> bool {
        !matches!(self, Self::Unknown)
    }
}

/// Bytes this reader cannot admit under the chunk format and compile policy.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ScanError {
    #[error("the chunk ends early")]
    Short,
    #[error("bytecode version {0} isn't one this reads")]
    Version(u8),
    #[error("types version {0} isn't one this reads")]
    TypesVersion(u8),
    #[error("opcode {0} isn't one this reads")]
    Opcode(u8),
    #[error("constant tag {0} isn't one this reads")]
    Constant(u8),
    #[error("a compile error: {0}")]
    Compile(String),
    #[error("the chunk requests native compile options")]
    NativeOptions,
    #[error("{0} bytes are left over")]
    Trailing(usize),
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn u8(&mut self) -> Result<u8, ScanError> {
        let byte = *self.bytes.get(self.at).ok_or(ScanError::Short)?;
        self.at += 1;
        Ok(byte)
    }

    fn take(&mut self, count: usize) -> Result<&'a [u8], ScanError> {
        let end = self.at.checked_add(count).ok_or(ScanError::Short)?;
        let bytes = self.bytes.get(self.at..end).ok_or(ScanError::Short)?;
        self.at = end;
        Ok(bytes)
    }

    fn u32(&mut self) -> Result<u32, ScanError> {
        let word = self.take(4)?;
        Ok(u32::from_le_bytes([word[0], word[1], word[2], word[3]]))
    }

    fn u64(&mut self) -> Result<u64, ScanError> {
        let mut bytes = [0; 8];
        bytes.copy_from_slice(self.take(8)?);
        Ok(u64::from_le_bytes(bytes))
    }

    fn varint(&mut self) -> Result<u64, ScanError> {
        let mut value = 0u64;
        for shift in (0..64).step_by(7) {
            let byte = self.u8()?;
            if shift == 63 && byte > 1 {
                return Err(ScanError::Short);
            }
            value |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(ScanError::Short)
    }

    fn count(&mut self) -> Result<usize, ScanError> {
        usize::try_from(self.varint()?).map_err(|_| ScanError::Short)
    }
}

/// Reads every function of a compiled chunk.
pub fn scan(bytes: &[u8]) -> Result<Findings, ScanError> {
    let mut reader = Reader { bytes, at: 0 };
    let version = reader.u8()?;
    if version == 0 {
        return Err(ScanError::Compile(String::from_utf8_lossy(&bytes[1..]).into_owned()));
    }
    if !(9..=14).contains(&version) {
        return Err(ScanError::Version(version));
    }
    let types_version = reader.u8()?;
    if !(1..=3).contains(&types_version) {
        return Err(ScanError::TypesVersion(types_version));
    }
    let mut findings = Findings::default();
    for _ in 0..reader.count()? {
        let length = reader.count()?;
        reader.take(length)?;
        findings.longest_string = findings.longest_string.max(length);
    }
    if types_version == 3 {
        while reader.u8()? != 0 {
            reader.varint()?;
        }
    }
    for _ in 0..reader.count()? {
        if version >= 12 {
            reader.varint()?;
        }
        function(&mut reader, version, &mut findings)?;
    }
    reader.varint()?; // the main function
    match bytes.len() - reader.at {
        0 => Ok(findings),
        left => Err(ScanError::Trailing(left)),
    }
}

fn function(reader: &mut Reader<'_>, version: u8, findings: &mut Findings) -> Result<(), ScanError> {
    reader.take(4)?; // max stack, parameters, upvalues, varargs
    let flags = reader.u8()?;
    if flags & NATIVE_OPTIONS != 0 {
        return Err(ScanError::NativeOptions);
    }
    let type_bytes = reader.count()?;
    reader.take(type_bytes)?;

    let code_len = reader.count()?;
    // Admit the complete encoded region before allocating or inspecting any claimed instructions.
    let code = reader.take(code_len.checked_mul(4).ok_or(ScanError::Short)?)?;
    let word_at = |pc: usize| {
        let at = pc * 4;
        u32::from_le_bytes([code[at], code[at + 1], code[at + 2], code[at + 3]])
    };
    let constants = constants(reader, findings)?;

    let mut operands = [Operand::Unknown; 256];
    let mut targets = vec![false; code_len];
    let mut pc = 0;
    while pc < code_len {
        let word = word_at(pc);
        let opcode = (word & 0xff) as u8;
        if opcode > op::LAST {
            return Err(ScanError::Opcode(opcode));
        }
        let length = if has_aux(opcode) { 2 } else { 1 };
        if length > code_len - pc {
            return Err(ScanError::Short);
        }
        let a = ((word >> 8) & 0xff) as u8;
        let b = ((word >> 16) & 0xff) as usize;
        let c = (word >> 24) as usize;
        let d = word.cast_signed() >> 16;
        // A forward jump can join two different expressions. Discard all previous
        // register facts at the join and at any non-arithmetic instruction.
        let jump = match opcode {
            3 => c as i32, // LOADB with a skip
            23..=32 | 56..=59 | 61 | 76..=80 | 88 => d,
            67 => word.cast_signed() >> 8, // JUMPX
            _ => 0,
        };
        if jump > 0
            && let Some(target) = targets.get_mut(pc + 1 + jump as usize)
        {
            *target = true;
        }
        if targets[pc] {
            operands.fill(Operand::Unknown);
        }
        findings.instructions += 1;
        findings.powers_and_remainders +=
            u32::from(matches!(opcode, op::POW | op::MOD | op::POWK | op::MODK));
        match opcode {
            op::POW | op::MOD => {
                if operands[b].constant() && operands[c].constant() {
                    findings.folded += 1;
                }
                if opcode == op::POW {
                    match operands[c] {
                        Operand::Literal(exponent) => findings.pow_literals.push(exponent),
                        _ => findings.pow += 1,
                    }
                }
            }
            op::POWK => match constants.get(c) {
                Some(Some(k)) if exact_power(*k) => {}
                Some(Some(k)) => findings.pow_constants.push(*k),
                _ => findings.pow_constants.push(f64::NAN),
            },
            op::FASTCALL | op::FASTCALL1 | op::FASTCALL2 | op::FASTCALL2K | op::FASTCALL3 => {
                findings.fastcalls_all.push(a);
                if !builtin_allowed(a) {
                    findings.fastcalls.push(a);
                }
            }
            op::FORGPREP => findings.generic_for += 1,
            op::SETGLOBAL => findings.global_writes += 1,
            op::SETUPVAL => findings.upvalue_writes += 1,
            op::CONCAT => findings.concats += 1,
            _ => {}
        }
        operands[usize::from(a)] = match opcode {
            op::LOADN => Operand::Literal(f64::from(d)),
            op::LOADK | op::LOADKX => {
                let index = if opcode == op::LOADKX { word_at(pc + 1) } else { d.cast_unsigned() };
                constants.get(index as usize).copied().flatten().map_or(Operand::Unknown, Operand::Literal)
            }
            op::MINUS if operands[b].constant() => Operand::Arithmetic,
            op::ADD..=op::DIV | op::IDIV if operands[b].constant() && operands[c].constant() => {
                Operand::Arithmetic
            }
            op::MINUS | op::ADD..=op::DIV | op::IDIV => Operand::Unknown,
            _ => {
                operands.fill(Operand::Unknown);
                Operand::Unknown
            }
        };
        pc += length;
    }

    for _ in 0..reader.count()? {
        reader.varint()?; // its child functions
    }
    reader.varint()?; // the line it starts on
    reader.varint()?; // its name
    if reader.u8()? != 0 {
        let gap_log2 = reader.u8()?;
        reader.take(code_len)?;
        // Luau indexes line intervals with a 32-bit instruction offset.
        if gap_log2 >= u32::BITS as u8 {
            return Err(ScanError::Short);
        }
        let intervals = (code_len.saturating_sub(1) >> gap_log2) + 1;
        reader.take(intervals.checked_mul(4).ok_or(ScanError::Short)?)?;
    }
    if reader.u8()? != 0 {
        for _ in 0..reader.count()? {
            reader.varint()?;
            reader.varint()?;
            reader.varint()?;
            reader.u8()?;
        }
        for _ in 0..reader.count()? {
            reader.varint()?;
        }
    }
    if version >= 11 {
        for _ in 0..reader.count()? {
            reader.u8()?;
            reader.varint()?;
        }
    }
    if version >= 12 && flags & INLINABLE != 0 {
        reader.varint()?;
    }
    Ok(())
}

/// `LPF_NATIVE_MODULE` and `LPF_NATIVE_FUNCTION`. The compiler also marks ordinary entry points
/// as `LPF_NATIVE_COLD`, which is a hint rather than a request for native compilation.
const NATIVE_OPTIONS: u8 = (1 << 0) | (1 << 2);
/// `LPF_INLINABLE`, which says a function carries a cost.
const INLINABLE: u8 = 1 << 3;

/// A function's constants: the numbers by position, with `None` for anything else.
fn constants(reader: &mut Reader<'_>, findings: &mut Findings) -> Result<Vec<Option<f64>>, ScanError> {
    let count = reader.count()?;
    // Every constant has at least its one-byte tag. Reject impossible counts before reserving.
    if count > reader.bytes.len() - reader.at {
        return Err(ScanError::Short);
    }
    let mut numbers = Vec::with_capacity(count);
    for _ in 0..count {
        let tag = reader.u8()?;
        let number = match tag {
            0 => None,
            1 => {
                reader.u8()?;
                None
            }
            2 => {
                let bits = reader.u64()?;
                let value = f64::from_bits(bits);
                findings.numbers.push(bits);
                findings.nonfinite_constants |= !value.is_finite();
                Some(value)
            }
            3 | 6 => {
                reader.varint()?;
                None
            }
            4 => {
                reader.u32()?;
                None
            }
            5 => {
                for _ in 0..reader.count()? {
                    reader.varint()?;
                }
                None
            }
            7 => {
                for _ in 0..4 {
                    findings.nonfinite_constants |= !f32::from_bits(reader.u32()?).is_finite();
                }
                None
            }
            8 => {
                for _ in 0..reader.count()? {
                    reader.varint()?;
                    reader.u32()?;
                }
                None
            }
            9 => {
                reader.u8()?;
                reader.varint()?;
                None
            }
            11 => {
                for _ in 0..4 {
                    findings.nonfinite_constants |= !f64::from_bits(reader.u64()?).is_finite();
                }
                None
            }
            tag => return Err(ScanError::Constant(tag)),
        };
        numbers.push(number);
    }
    Ok(numbers)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn varint(mut value: u64) -> Vec<u8> {
        let mut bytes = Vec::new();
        while value >= 128 {
            bytes.push(value as u8 | 128);
            value >>= 7;
        }
        bytes.push(value as u8);
        bytes
    }

    fn function_prefix() -> Vec<u8> {
        // Version 9, types 1, no strings, one function, four header bytes, flags, no type bytes.
        vec![9, 1, 0, 1, 0, 0, 0, 0, 0, 0]
    }

    #[test]
    fn the_native_cold_hint_is_allowed() {
        let mut cold = function_prefix();
        cold[8] = 1 << 1; // LPF_NATIVE_COLD
        cold.push(1);
        cold.extend(22u32.to_le_bytes()); // RETURN
        cold.extend([0; 7]); // constants, children, line, name, line info, debug info, main
        assert_eq!(scan(&cold).unwrap().instructions, 1);
    }

    #[test]
    fn all_vector_constant_lanes_must_be_finite() {
        fn vector_findings(
            tag: u8,
            lanes: impl IntoIterator<Item = impl IntoIterator<Item = u8>>,
        ) -> Findings {
            let mut bytes = vec![1, tag];
            bytes.extend(lanes.into_iter().flatten());
            let mut reader = Reader { bytes: &bytes, at: 0 };
            let mut findings = Findings::default();
            assert_eq!(constants(&mut reader, &mut findings).unwrap(), [None]);
            assert_eq!(reader.at, bytes.len());
            assert!(findings.numbers.is_empty(), "the scalar diagnostic stays scalar");
            findings
        }

        let finite_f32 = [1.0_f32, -0.0, 0.0, f32::MAX];
        let finite_f64 = [1.0_f64, -0.0, 0.0, f64::MAX];
        assert!(vector_findings(7, finite_f32.map(f32::to_le_bytes)).violation().is_none());
        assert!(vector_findings(11, finite_f64.map(f64::to_le_bytes)).violation().is_none());
        for lane in 0..4 {
            let mut single = finite_f32;
            single[lane] = f32::NAN;
            assert!(vector_findings(7, single.map(f32::to_le_bytes)).violation().is_some(), "{lane}");
            let mut double = finite_f64;
            double[lane] = f64::INFINITY;
            assert!(vector_findings(11, double.map(f64::to_le_bytes)).violation().is_some(), "{lane}");
        }
    }

    #[test]
    fn impossible_code_and_constant_counts_are_rejected_before_reserving() {
        let mut code = function_prefix();
        code.extend(varint(u64::from(u32::MAX)));
        assert_eq!(scan(&code), Err(ScanError::Short));
        let mut constants = function_prefix();
        constants.push(0); // no code
        constants.extend(varint(u64::from(u32::MAX)));
        assert_eq!(scan(&constants), Err(ScanError::Short));
    }

    #[test]
    fn missing_auxiliary_words_and_invalid_line_shifts_are_rejected() {
        let mut aux = function_prefix();
        aux.push(1);
        aux.extend(u32::from(op::GETGLOBAL).to_le_bytes());
        aux.push(0); // no constants
        aux.extend([0; 6]); // complete children/line/name/debug metadata and main function
        assert_eq!(scan(&aux), Err(ScanError::Short));

        let mut lines = function_prefix();
        lines.push(1);
        lines.extend(22u32.to_le_bytes()); // RETURN
        lines.extend([0, 0, 0, 0, 1, 255, 0]); // constants, children, line, name, line info
        assert_eq!(scan(&lines), Err(ScanError::Short));
    }

    #[test]
    fn a_varint_must_fit_without_discarding_high_bits() {
        let mut reader = Reader { bytes: &[255, 255, 255, 255, 255, 255, 255, 255, 255, 2], at: 0 };
        assert_eq!(reader.varint(), Err(ScanError::Short));
    }
}
