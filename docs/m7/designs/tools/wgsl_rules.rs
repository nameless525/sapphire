//! WGSL rules that two text checks share: `R12` in `render_core_v2.rs`, for the shaders of the engine, and `P6` in
//! `procgen_v2/proc_gfx.rs`, for custom shaders. The lexer, the refused names and the limits of private and
//! function memory, nesting and reads have their one source here, so both checks give the same answer on them. D17
//! lists the rules that only one of the two has. `wgsl_gate_cases.txt` holds modules that both must judge as written
//! there.
//!
//! Neither check reads the index of a bind group, the number of samplers, the size of a uniform buffer or the
//! number of storage textures. The cook takes these from Naga reflection and compares them with the tier limits.

use std::cell::Cell;
use std::collections::HashMap;

/// All `var<private>` memory that one entry point can reach. The value of the WGSL specification, section 2.4 "Limits"
/// (<https://www.w3.org/TR/WGSL/#limits>), for the private variables that one shader accesses statically. A compiler
/// must accept a shader within these limits and may refuse one above them. Naga does not check the two memory limits.
pub const MAX_PRIVATE_BYTES: u64 = 8_192;
/// All variables that one function declares. The value of the same table.
pub const MAX_FUNCTION_BYTES: u64 = 8_192;
/// Open braces in one place, the body of a function included. The value of the same table for nested statements.
pub const MAX_BRACES: u32 = 127;
/// Open `(` and `[` in one place. A limit of this engine, not of WGSL. It bounds how often a check looks ahead over
/// the same text.
pub const MAX_BRACKETS: u32 = 127;
/// Size of the largest value that an operator or a built-in function gives, a `mat4x4f`.
const MAX_PLAIN_BYTES: u64 = 64;
/// Bytes that a check may read before it refuses a source: tokens, blanks, comments and every look ahead. The memory
/// rule looks names up by reading the source again, so its work grows with the number of variables times the length
/// of the source.
pub const MAX_READ_BYTES: u64 = 64 << 20;
/// Steps from a name to its type, and levels of a type.
const MAX_DEPTH: u32 = 16;

/// Bytes of names and numbers. Bytes past ASCII join a name, which the rules then refuse.
pub const WGSL_IS_IDENT: [bool; 256] = {
    let mut t = [false; 256];
    let mut b = 0usize;
    while b < 256 {
        let ch = b as u8;
        t[b] = matches!(ch, b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_' | 0x80..=0xFF);
        b += 1;
    }
    t
};

/// Tokens of a WGSL source: names, numbers and single bytes of punctuation. Spaces and comments never reach the
/// rules, so `var/*c*/<uniform>` reads as `var<uniform>`. A clone looks ahead.
pub trait WgslTokens<'a>: Clone {
    fn token(&mut self) -> Option<&'a [u8]>;
    /// Place in the source. It grows with every token.
    fn at(&self) -> usize;
    /// Counts `bytes` as read, in all clones. False once they are more than `MAX_READ_BYTES`: there are no more tokens
    /// then, and `WgslMemory::finish` refuses the source.
    fn charge(&self, bytes: u64) -> bool;
}

/// True at a line break of WGSL: U+000A to U+000D, U+0085, U+2028 or U+2029. Each one ends a `//` comment.
pub fn is_wgsl_line_break(rest: &[u8]) -> bool {
    matches!(rest, [0x0A..=0x0D, ..] | [0xC2, 0x85, ..] | [0xE2, 0x80, 0xA8 | 0xA9, ..])
}

/// Reads tokens straight from the source, nested `/* /* */ */` included. Allocates nothing.
#[derive(Clone)]
pub struct WgslLexer<'a> {
    src: &'a [u8],
    pos: usize,
    pub lines: usize,
    pub unclosed: bool,
    lexed: &'a Cell<u64>, // bytes read, looking ahead included
}

impl<'a> WgslLexer<'a> {
    pub fn new(src: &'a [u8], lexed: &'a Cell<u64>) -> Self {
        Self { src, pos: 0, lines: 1, unclosed: false, lexed }
    }

    #[inline(never)]
    fn skip_blanks(&mut self) {
        let src = self.src;
        while let Some(&b) = src.get(self.pos) {
            if b.is_ascii_whitespace() || b == 0x0B {
                self.lines += usize::from(b == b'\n');
                self.pos += 1;
            } else if b == b'/' && src.get(self.pos + 1) == Some(&b'/') {
                while self.pos < src.len() && !is_wgsl_line_break(&src[self.pos..]) {
                    self.pos += 1;
                }
            } else if b == b'/' && src.get(self.pos + 1) == Some(&b'*') {
                let mut depth = 0u32;
                loop {
                    match (src.get(self.pos), src.get(self.pos + 1)) {
                        (Some(b'/'), Some(b'*')) => (depth, self.pos) = (depth + 1, self.pos + 2),
                        (Some(b'*'), Some(b'/')) => (depth, self.pos) = (depth - 1, self.pos + 2),
                        (Some(&b), _) => (self.lines, self.pos) = (self.lines + usize::from(b == b'\n'), self.pos + 1),
                        (None, _) => {
                            self.unclosed = true;
                            return;
                        }
                    }
                    if depth == 0 {
                        break;
                    }
                }
            } else {
                return;
            }
        }
    }
}

impl<'a> WgslTokens<'a> for WgslLexer<'a> {
    #[inline(always)]
    fn token(&mut self) -> Option<&'a [u8]> {
        if self.lexed.get() > MAX_READ_BYTES {
            return None;
        }
        let (src, from) = (self.src, self.pos);
        // Most tokens have no leading space or just one. Keep the loop over comments
        // out of the common path while still charging all bytes and counting every LF.
        let mut start = from;
        if src.get(start) == Some(&b' ') {
            start += 1;
        }
        if matches!(src.get(start), Some(b' ' | 9..=13 | b'/')) {
            self.pos = start;
            self.skip_blanks();
            start = self.pos;
        }
        let mut end = start;
        if let Some(&b) = src.get(start) {
            end += 1;
            if b.is_ascii_digit() || (b == b'.' && src.get(end).is_some_and(u8::is_ascii_digit)) {
                while let Some(&c) = src.get(end) {
                    if !WGSL_IS_IDENT[c as usize] && c != b'.'
                        && !(matches!(c, b'+' | b'-') && is_wgsl_exponent(&src[start..end]))
                    {
                        break;
                    }
                    end += 1;
                }
            } else if WGSL_IS_IDENT[b as usize] {
                while src.get(end).is_some_and(|&c| WGSL_IS_IDENT[c as usize]) {
                    end += 1;
                }
            }
        }
        self.pos = end;
        self.charge((self.pos - from) as u64);
        (self.pos > start).then(|| &src[start..self.pos])
    }

    fn at(&self) -> usize {
        self.pos
    }

    #[inline]
    fn charge(&self, bytes: u64) -> bool {
        self.lexed.set(self.lexed.get() + bytes);
        self.lexed.get() <= MAX_READ_BYTES
    }
}

/// Open braces and brackets of a source.
#[derive(Clone, Copy, Default)]
pub struct WgslNesting {
    pub braces: u32,
    brackets: u32,
}

impl WgslNesting {
    /// Takes each token in order. False where the source nests deeper than `MAX_BRACES` or `MAX_BRACKETS`.
    #[inline]
    pub fn see(&mut self, tok: &[u8]) -> bool {
        match tok {
            b"{" => self.braces += 1,
            b"}" => self.braces = self.braces.saturating_sub(1),
            b"(" | b"[" => self.brackets += 1,
            b")" | b"]" => self.brackets = self.brackets.saturating_sub(1),
            _ => {}
        }
        self.braces <= MAX_BRACES && self.brackets <= MAX_BRACKETS
    }
}

/// True if a sign after `number` belongs to it, as in `1.0e-5` or `0x1p-3`.
#[inline]
pub fn is_wgsl_exponent(number: &[u8]) -> bool {
    let hex = number.len() > 1 && matches!(number[1], b'x' | b'X');
    matches!((hex, number[number.len() - 1]), (false, b'e' | b'E') | (true, b'p' | b'P'))
}

/// True for a token that both checks refuse: `alias`, which would hide a type from them, and these features outside
/// WebGPU core: `enable`, `override`, half precision and 64-bit types and literals such as `f16`, `0.5h`, `u64` or
/// `1lu`, `immediate`, `push_constant`, `binding_array`, and the `subgroup` and `quad` families by prefix. Naga needs
/// no `enable` for the 64-bit types. It refuses other extensions with the capabilities of the device floor.
pub fn is_banned_wgsl_name(tok: &[u8]) -> bool {
    tok.starts_with(b"subgroup")
        || tok.starts_with(b"quad")
        || matches!(tok, b"num_subgroups" | b"immediate" | b"push_constant" | b"binding_array" | b"override" | b"enable" | b"alias")
        || matches!(tok, b"f16" | b"vec2h" | b"vec3h" | b"vec4h" | b"f64" | b"i64" | b"u64")
        || matches!(tok, [b'm', b'a', b't', b'2'..=b'4', b'x', b'2'..=b'4', b'h'])
        || matches!(tok, [b'0'..=b'9' | b'.', .., b'h'] | [b'0'..=b'9' | b'.', .., b'l', b'u' | b'i' | b'f'])
        || !tok.is_ascii()
}

/// True for the name of a built-in type. WGSL lets a struct or a function take such a name, and the checks would
/// then read the wrong size, so both refuse it.
pub fn is_wgsl_type_name(tok: &[u8]) -> bool {
    plain_layout(tok).is_some()
        || matches!(tok, b"atomic" | b"array" | b"ptr" | b"sampler" | b"sampler_comparison")
        || is_wgsl_texture_type(tok)
}

/// The 17 texture types of WGSL.
pub fn is_wgsl_texture_type(tok: &[u8]) -> bool {
    let Some(kind) = tok.strip_prefix(b"texture_") else { return false };
    matches!(
        kind,
        b"1d" | b"2d" | b"2d_array" | b"3d" | b"cube" | b"cube_array" | b"multisampled_2d"
            | b"depth_2d" | b"depth_2d_array" | b"depth_cube" | b"depth_cube_array" | b"depth_multisampled_2d"
            | b"storage_1d" | b"storage_2d" | b"storage_2d_array" | b"storage_3d" | b"external"
    )
}

/// Size and alignment of a scalar, vector or matrix of 4 B components. A `bool` counts as 4 B.
fn plain_layout(tok: &[u8]) -> Option<(u64, u64)> {
    let align = |rows: u8| if rows == b'2' { 8 } else { 16 };
    match tok {
        b"u32" | b"i32" | b"f32" | b"bool" => Some((4, 4)),
        [b'v', b'e', b'c', n @ b'2'..=b'4'] | [b'v', b'e', b'c', n @ b'2'..=b'4', b'f' | b'i' | b'u'] => {
            Some((u64::from(n - b'0') * 4, align(*n)))
        }
        [b'm', b'a', b't', cols @ b'2'..=b'4', b'x', rows @ b'2'..=b'4']
        | [b'm', b'a', b't', cols @ b'2'..=b'4', b'x', rows @ b'2'..=b'4', b'f'] => {
            Some((u64::from(cols - b'0') * align(*rows), align(*rows)))
        }
        _ => None,
    }
}

/// A type: the place of its text, or the size of a plain value that an expression gives.
#[derive(Clone)]
enum Ty<T> {
    Text(T),
    Bytes(u64),
}

/// A member of a struct, with the place of its type and the values of `@size` and `@align`.
struct Member<'a, T> {
    name: &'a [u8],
    at: T,
    size: Option<u64>,
    align: Option<u64>,
}

/// What a name stands for, with the place after the name.
#[derive(Clone)]
enum Decl<T> {
    Struct(T),
    Function(T),
    /// A constant. Its value sees the declarations in front of the second field.
    Const(T, usize),
    /// A variable or parameter, or a `let`.
    Value(T, usize),
}

/// Counts private and function memory while a check reads the tokens of a module. It fails closed: a variable
/// whose type it can not read refuses the module, and a type in the source is the cure. A variable without a type
/// counts as the type of its value, or as 64 B if an operator or a built-in function gives the value.
pub struct WgslMemory<T> {
    module: T,
    function: Option<T>, // after its `fn`
    depth: u32,
    private_bytes: u64,
    function_bytes: u64,
    refused: bool,
}

impl<'a, T: WgslTokens<'a>> WgslMemory<T> {
    pub fn new(module: &T) -> Self {
        Self { module: module.clone(), function: None, depth: 0, private_bytes: 0, function_bytes: 0, refused: false }
    }

    /// Takes each token of the module in order, with the place after it.
    #[inline]
    pub fn see(&mut self, tok: &[u8], after: &T) {
        match tok {
            b"{" => self.depth += 1,
            b"}" => self.depth = self.depth.saturating_sub(1),
            b"fn" => (self.function, self.function_bytes) = (Some(after.clone()), 0),
            b"var" => self.variable(after.clone()),
            _ => {}
        }
    }

    /// True if the whole module keeps to both limits and the check read no more than `MAX_READ_BYTES`.
    pub fn finish(mut self) -> bool {
        self.refused |= !self.module.charge(0);
        // The sum over the module is the cheap test. Only a module above it needs the calls of each entry point.
        !self.refused && (self.private_bytes <= MAX_PRIVATE_BYTES || self.entry_points_fit() == Some(true))
    }

    fn next(&mut self, t: &mut T) -> Option<&'a [u8]> {
        let tok = t.token();
        self.refused |= !t.charge(0);
        tok.filter(|_| !self.refused)
    }

    fn peek(&mut self, t: &T) -> Option<&'a [u8]> {
        self.next(&mut t.clone())
    }

    fn skip_brackets(&mut self, t: &mut T) -> Option<()> {
        let mut depth = 1u32;
        while depth > 0 {
            match self.next(t)? {
                b"(" | b"[" | b"{" => depth += 1,
                b")" | b"]" | b"}" => depth -= 1,
                _ => {}
            }
        }
        Some(())
    }

    fn variable(&mut self, mut t: T) {
        if self.refused {
            return;
        }
        let local = self.depth > 0;
        let bytes = self.variable_bytes(&mut t);
        match (local, bytes) {
            (_, None) => self.refused = true,
            (_, Some(None)) => {}
            (true, Some(Some(size))) => {
                self.function_bytes = self.function_bytes.saturating_add(size);
                self.refused |= self.function_bytes > MAX_FUNCTION_BYTES;
            }
            (false, Some(Some(size))) => self.private_bytes = self.private_bytes.saturating_add(size),
        }
    }

    /// Size of the variable after `var`, `Some(None)` for one in another address space.
    fn variable_bytes(&mut self, t: &mut T) -> Option<Option<u64>> {
        let before = t.at();
        let (name, space) = self.declared_name(t)?;
        if name.is_empty() || (self.depth == 0 && space != b"private") {
            return Some(None);
        }
        let ty = self.declared_type(t, before, 0)?;
        self.size(ty, 0).map(|(size, _)| Some(size))
    }

    /// Name and address space of a declaration, from the place after `var`, `let` or `const`.
    fn declared_name(&mut self, t: &mut T) -> Option<(&'a [u8], &'a [u8])> {
        let mut name = self.next(t)?;
        let mut space: &[u8] = b"";
        if name == b"<" {
            space = self.next(t)?;
            while self.next(t)? != b">" {}
            name = self.next(t)?;
        }
        Some((name, space))
    }

    /// Type of a declaration from the place after its name: the written one, or that of its value.
    fn declared_type(&mut self, t: &mut T, before: usize, depth: u32) -> Option<Ty<T>> {
        match self.next(t)? {
            b":" => Some(Ty::Text(t.clone())),
            b"=" => self.value(t, before, depth + 1),
            _ => None,
        }
    }

    /// Type of the expression at `t`. An operator works on scalars, vectors and matrices only.
    fn value(&mut self, t: &T, before: usize, depth: u32) -> Option<Ty<T>> {
        (depth < MAX_DEPTH).then_some(())?;
        let mut after = t.clone();
        self.skip_operand(&mut after)?;
        match self.peek(&after) {
            Some(b";" | b"," | b")" | b"]") => self.operand(&mut t.clone(), before, depth),
            Some(_) => Some(Ty::Bytes(MAX_PLAIN_BYTES)),
            None => None,
        }
    }

    /// Moves `t` past one operand: signs, a name, number or bracket, and what follows it directly.
    fn skip_operand(&mut self, t: &mut T) -> Option<()> {
        let mut first = self.next(t)?;
        while matches!(first, b"-" | b"!" | b"~" | b"&" | b"*") {
            first = self.next(t)?;
        }
        if first == b"(" {
            self.skip_brackets(t)?;
        } else if self.is_template(first, t) {
            self.next(t)?;
            self.skip_type(t)?;
            while self.peek(t)? == b"," {
                self.next(t)?;
                self.skip_type(t)?;
            }
            (self.next(t)? == b">").then_some(())?;
        }
        loop {
            match self.peek(t)? {
                b"(" | b"[" => {
                    self.next(t)?;
                    self.skip_brackets(t)?;
                }
                b"." => {
                    self.next(t)?;
                    self.next(t)?;
                }
                _ => return Some(()),
            }
        }
    }

    /// True if a `<` after this name opens a template list and compares nothing.
    fn is_template(&mut self, name: &[u8], after: &T) -> bool {
        (is_wgsl_type_name(name) || name == b"bitcast") && self.peek(after) == Some(b"<")
    }

    fn operand(&mut self, t: &mut T, before: usize, depth: u32) -> Option<Ty<T>> {
        // A pointer, its dereference and an address all have the type of what they name: `pointee` drops the `ptr`.
        let (mut here, mut name) = (t.clone(), self.next(t)?);
        while matches!(name, b"-" | b"!" | b"~" | b"&" | b"*") {
            (here, name) = (t.clone(), self.next(t)?);
        }
        let ty = match name {
            b"(" => {
                let ty = self.value(t, before, depth + 1)?;
                self.skip_brackets(t)?;
                ty
            }
            b"true" | b"false" => Ty::Bytes(4),
            _ if name[0].is_ascii_digit() || (name[0] == b'.' && name.len() > 1) => Ty::Bytes(4),
            _ if matches!(self.peek(t), Some(b"(" | b"<")) && is_wgsl_type_name(name) => {
                let inferred = name == b"array" && self.peek(t) == Some(b"(");
                let ty = if inferred { self.inferred_array(t, before, depth)? } else { Ty::Text(here.clone()) };
                *t = here;
                self.next(t)?;
                if self.is_template(name, t) {
                    self.next(t)?;
                    while self.peek(t)? != b">" {
                        self.skip_type(t)?;
                        if self.peek(t)? == b"," {
                            self.next(t)?;
                        }
                    }
                    self.next(t)?;
                }
                self.skip_call(t)?;
                ty
            }
            _ => match self.find(name, before) {
                Some(Decl::Struct(_)) => {
                    self.skip_call(t)?;
                    Ty::Text(here)
                }
                Some(Decl::Function(mut header)) => {
                    self.skip_call(t)?;
                    self.result_type(&mut header)?
                }
                Some(Decl::Const(mut at, before) | Decl::Value(mut at, before)) => self.declared_type(&mut at, before, depth)?,
                None if name == b"workgroupUniformLoad" => {
                    let mut argument = t.clone();
                    self.next(&mut argument)?;
                    let ty = self.value(&argument, before, depth + 1)?;
                    self.skip_call(t)?;
                    ty
                }
                None => {
                    // A built-in function. No other name is left over in a valid module.
                    if name == b"bitcast" {
                        while self.peek(t)? != b"(" {
                            self.next(t)?;
                        }
                    }
                    self.skip_call(t)?;
                    Ty::Bytes(MAX_PLAIN_BYTES)
                }
            },
        };
        let mut ty = self.pointee(ty)?;
        loop {
            match self.peek(t) {
                Some(b".") => {
                    self.next(t)?;
                    let member = self.next(t)?;
                    ty = self.member_type(ty, member)?;
                }
                Some(b"[") => {
                    self.next(t)?;
                    self.skip_brackets(t)?;
                    ty = self.element_type(ty)?;
                }
                _ => return Some(ty),
            }
        }
    }

    fn skip_call(&mut self, t: &mut T) -> Option<()> {
        (self.next(t)? == b"(").then_some(())?;
        self.skip_brackets(t)
    }

    /// `array(a, b, c)` holds as many elements as it has arguments, each of the type of the first one.
    fn inferred_array(&mut self, t: &T, before: usize, depth: u32) -> Option<Ty<T>> {
        let mut t = t.clone();
        self.next(&mut t)?;
        let first = self.value(&t, before, depth + 1)?;
        let (size, align) = self.size(first, depth + 1)?;
        let mut count = 0u64;
        while self.peek(&t)? != b")" {
            count += 1;
            loop {
                match self.next(&mut t)? {
                    b"," => break,
                    b"(" | b"[" => self.skip_brackets(&mut t)?,
                    // `array<vec2<f32>, 2>(..)` as an argument: its commas belong to the template list.
                    name if self.is_template(name, &t) => {
                        self.next(&mut t)?;
                        while self.peek(&t)? != b">" {
                            self.skip_type(&mut t)?;
                            if self.peek(&t)? == b"," {
                                self.next(&mut t)?;
                            }
                        }
                    }
                    _ => {}
                }
                if self.peek(&t)? == b")" {
                    break;
                }
            }
        }
        Some(Ty::Bytes(size.next_multiple_of(align).saturating_mul(count)))
    }

    /// Type after the `->` of a function, from the place after its name.
    fn result_type(&mut self, t: &mut T) -> Option<Ty<T>> {
        self.skip_call(t)?;
        (self.next(t)? == b"-" && self.next(t)? == b">").then_some(())?;
        while self.peek(t)? == b"@" {
            self.next(t)?;
            self.next(t)?;
            if self.peek(t)? == b"(" {
                self.skip_call(t)?;
            }
        }
        Some(Ty::Text(t.clone()))
    }

    /// Drops the `ptr<space, T>` around a type.
    fn pointee(&mut self, ty: Ty<T>) -> Option<Ty<T>> {
        if let Ty::Text(at) = &ty {
            let mut t = at.clone();
            if self.next(&mut t)? == b"ptr" {
                while self.next(&mut t)? != b"," {}
                return Some(Ty::Text(t));
            }
        }
        Some(ty)
    }

    fn member_type(&mut self, ty: Ty<T>, member: &[u8]) -> Option<Ty<T>> {
        let mut t = match ty {
            Ty::Text(t) => t,
            plain => return Some(plain), // a component, or a member of a built-in result such as `frexp(x).exp`
        };
        let name = self.next(&mut t)?;
        if plain_layout(name).is_some() {
            return Some(Ty::Bytes(4 * member.len().min(4) as u64)); // `v.x` to `v.xyzw`
        }
        let Some(Decl::Struct(mut body)) = self.find(name, 0) else { return None };
        (self.next(&mut body)? == b"{").then_some(())?;
        while let Some(found) = self.next_member(&mut body)? {
            if found.name == member {
                return Some(Ty::Text(found.at));
            }
        }
        None
    }

    fn element_type(&mut self, ty: Ty<T>) -> Option<Ty<T>> {
        let mut t = match ty {
            Ty::Text(t) => t,
            plain => return Some(plain),
        };
        let name = self.next(&mut t)?;
        if name == b"array" {
            return (self.next(&mut t)? == b"<").then_some(Ty::Text(t));
        }
        plain_layout(name).map(|(_, align)| Ty::Bytes(if name.starts_with(b"vec") { 4 } else { align }))
    }

    /// The next member, or `Some(None)` at the end of the struct.
    fn next_member(&mut self, body: &mut T) -> Option<Option<Member<'a, T>>> {
        let (mut size, mut align) = (None, None);
        loop {
            match self.next(body)? {
                b"}" => return Some(None),
                b"," => {}
                b"@" => {
                    let attribute = self.next(body)?;
                    if self.peek(body)? == b"(" {
                        let mut value = body.clone();
                        self.next(&mut value)?;
                        match attribute {
                            b"size" => size = Some(self.count(&mut value)?),
                            b"align" => align = Some(self.count(&mut value).filter(|v| v.is_power_of_two())?),
                            _ => {}
                        }
                        self.skip_call(body)?;
                    }
                }
                name => {
                    (self.next(body)? == b":").then_some(())?;
                    let at = body.clone();
                    self.skip_type(body)?;
                    return Some(Some(Member { name, at, size, align }));
                }
            }
        }
    }

    /// Size and alignment in bytes. `None` for a type that has none or that this check can not read.
    fn size(&mut self, ty: Ty<T>, depth: u32) -> Option<(u64, u64)> {
        (depth < MAX_DEPTH).then_some(())?;
        let mut t = match ty {
            Ty::Text(t) => t,
            // 12 B are a vec3, which aligns to 16 B.
            Ty::Bytes(size) => return Some((size, size.next_power_of_two().clamp(4, 16))),
        };
        let name = self.next(&mut t)?;
        if let Some(layout) = plain_layout(name) {
            return Some(layout);
        }
        if name == b"atomic" {
            return Some((4, 4));
        }
        if name == b"array" {
            (self.next(&mut t)? == b"<").then_some(())?;
            let (size, align) = self.size(Ty::Text(t.clone()), depth + 1)?;
            self.skip_type(&mut t)?;
            (self.next(&mut t)? == b",").then_some(())?;
            let count = self.count(&mut t)?;
            return Some((size.checked_next_multiple_of(align)?.saturating_mul(count), align));
        }
        let Some(Decl::Struct(mut body)) = self.find(name, 0) else { return None };
        (self.next(&mut body)? == b"{").then_some(())?;
        let (mut end, mut align) = (0u64, 1u64);
        while let Some(member) = self.next_member(&mut body)? {
            let (size, member_align) = self.size(Ty::Text(member.at), depth + 1)?;
            let member_align = member.align.unwrap_or(member_align);
            end = end.checked_next_multiple_of(member_align)?.saturating_add(member.size.unwrap_or(size));
            align = align.max(member_align);
        }
        Some((end.checked_next_multiple_of(align)?, align))
    }

    /// One integer literal, or the name of a constant that is one. No other declaration gives an array length.
    fn count(&mut self, t: &mut T) -> Option<u64> {
        let mut at = t.clone();
        for _ in 0..MAX_DEPTH {
            let place = at.at();
            let tok = self.next(&mut at)?;
            matches!(self.peek(&at)?, b"," | b">" | b")" | b";").then_some(())?;
            if tok[0].is_ascii_digit() {
                let text = std::str::from_utf8(tok).ok()?.trim_end_matches(['u', 'i']);
                let hex = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X"));
                return hex.map_or_else(|| text.parse::<u32>(), |hex| u32::from_str_radix(hex, 16)).ok().map(u64::from);
            }
            let Some(Decl::Const(mut value, _)) = self.find(tok, place) else { return None };
            if self.next(&mut value)? == b":" {
                self.skip_type(&mut value)?;
                (self.next(&mut value)? == b"=").then_some(())?;
            }
            at = value;
        }
        None
    }

    /// Moves `t` to the `,`, `>`, `=`, `{`, `}`, `)` or `;` that ends the type.
    fn skip_type(&mut self, t: &mut T) -> Option<()> {
        let mut angle = 0u32;
        loop {
            let mut after = t.clone();
            match self.next(&mut after)? {
                b"," | b">" | b"=" | b"{" | b"}" | b")" | b";" if angle == 0 => return Some(()),
                b"<" => angle += 1,
                b">" => angle -= 1,
                b"(" => self.skip_brackets(&mut after)?,
                _ => {}
            }
            *t = after;
        }
    }

    /// The innermost declaration of `name` that a use at `place` sees.
    fn find(&mut self, name: &[u8], place: usize) -> Option<Decl<T>> {
        if let Some(function) = self.function.clone().filter(|f| f.at() < place) {
            let local = self.find_local(function, name, place);
            if local.is_some() || self.refused {
                return local;
            }
        }
        let mut t = self.module.clone();
        let mut depth = 0u32;
        loop {
            let before = t.at();
            let tok = self.next(&mut t)?;
            match tok {
                b"{" | b"(" => depth += 1,
                b"}" | b")" => depth = depth.saturating_sub(1),
                b"struct" | b"fn" | b"const" | b"var" if depth == 0 => {
                    let mut at = t.clone();
                    if self.declared_name(&mut at)?.0 == name {
                        return Some(match tok {
                            b"struct" => Decl::Struct(at),
                            b"fn" => Decl::Function(at),
                            b"const" => Decl::Const(at, before),
                            _ => Decl::Value(at, before),
                        });
                    }
                }
                _ => {}
            }
        }
    }

    /// Parameters and local declarations between the start of the function and `place`. The body sees the parameters.
    /// The types in the header of a function do not.
    fn find_local(&mut self, mut t: T, name: &[u8], place: usize) -> Option<Decl<T>> {
        // Declarations of the name in open scopes, with the depth of each. More than 8 refuse the module.
        let mut open: [Option<(u32, Decl<T>)>; 8] = std::array::from_fn(|_| None);
        let (mut len, mut depth) = (0usize, 0u32);
        let (mut header, mut for_header) = (true, false);
        let mut unfinished = None; // no name sees itself in its own type or value
        loop {
            let before = t.at();
            let Some(tok) = self.next(&mut t) else { break };
            if t.at() > place {
                break;
            }
            let mut found = None;
            match tok {
                b"fn" => header = true,
                b"{" => (depth, header, for_header) = (depth + 1, false, false),
                b"}" => {
                    depth = depth.saturating_sub(1);
                    while len > 0 && open[len - 1].as_ref().is_some_and(|o| o.0 > depth) {
                        len -= 1;
                    }
                }
                // What the header of a loop declares belongs to the block that follows.
                b"for" => for_header = true,
                b"let" | b"const" | b"var" if depth > 0 => {
                    let mut at = t.clone();
                    if self.declared_name(&mut at)?.0 == name {
                        let decl = if tok == b"const" { Decl::Const(at, before) } else { Decl::Value(at, before) };
                        unfinished = Some((depth + u32::from(for_header), decl));
                    }
                }
                b";" => found = unfinished.take(),
                _ if header && depth == 0 && tok == name && self.peek(&t) == Some(b":") => {
                    found = Some((1, Decl::Value(t.clone(), before)));
                }
                _ => {}
            }
            if found.is_some() {
                if len == open.len() {
                    self.refused = true;
                    return None;
                }
                open[len] = found;
                len += 1;
            }
        }
        if header {
            return None;
        }
        len.checked_sub(1).and_then(|last| open[last].take()).map(|(_, decl)| decl)
    }

    /// Adds up the private variables that each entry point names, itself or in a function that it calls. A local
    /// name that hides a private variable counts as a use of it.
    fn entry_points_fit(&mut self) -> Option<bool> {
        let mut t = self.module.clone();
        let (mut functions, mut privates) = (HashMap::new(), HashMap::new());
        let mut bodies = Vec::new();
        let (mut depth, mut entry) = (0u32, false);
        self.function = None;
        self.depth = 0;
        while let Some(tok) = self.next(&mut t) {
            match tok {
                b"{" | b"(" => depth += 1,
                b"}" | b")" => depth = depth.saturating_sub(1),
                b"@" if depth == 0 => entry |= matches!(self.peek(&t)?, b"vertex" | b"fragment" | b"compute"),
                b"fn" if depth == 0 => {
                    let name = self.peek(&t)?;
                    functions.insert(name, bodies.len());
                    bodies.push((t.clone(), std::mem::take(&mut entry)));
                }
                b"var" if depth == 0 => {
                    let mut at = t.clone();
                    if let Some(size) = self.variable_bytes(&mut at)? {
                        let name = self.declared_name(&mut t.clone())?.0;
                        // WGSL has no second declaration of a name in one scope.
                        if privates.insert(name, (privates.len(), size)).is_some() {
                            return Some(false);
                        }
                    }
                }
                _ => {}
            }
        }
        for start in 0..bodies.len() {
            if !bodies[start].1 {
                continue;
            }
            let (mut called, mut used) = (vec![false; bodies.len()], vec![false; privates.len()]);
            let (mut todo, mut bytes) = (vec![start], 0u64);
            called[start] = true;
            t.charge((bodies.len() + privates.len()) as u64);
            while let Some(f) = todo.pop() {
                let mut t = bodies[f].0.clone();
                let (mut depth, mut prev): (u32, &[u8]) = (0, b"");
                loop {
                    let tok = self.next(&mut t)?;
                    match tok {
                        b"{" => depth += 1,
                        b"}" if depth == 1 => break,
                        b"}" => depth = depth.checked_sub(1)?,
                        _ if depth > 0 && prev != b"." => {
                            if let Some(&(i, size)) = privates.get(tok) {
                                if !std::mem::replace(&mut used[i], true) {
                                    bytes = bytes.saturating_add(size);
                                }
                            }
                            if let Some(&f) = functions.get(tok) {
                                if !std::mem::replace(&mut called[f], true) {
                                    todo.push(f);
                                }
                            }
                        }
                        _ => {}
                    }
                    prev = tok;
                }
            }
            if bytes > MAX_PRIVATE_BYTES {
                return Some(false);
            }
        }
        Some(!self.refused)
    }
}
