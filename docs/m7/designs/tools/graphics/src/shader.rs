// VX4. Pre-WGSL AST constant-branch pruning, reused Naga Validator, content-addressed
// cook cache, and Naga 30.0.2 validation of fixed transfer WGSL shaders.
use naga::{
    AddressSpace::*,
    Arena, ArraySize, BinaryOperator, Block, Constant, Expression, Handle, ImageClass,
    ImageDimension, Literal, MathFunction, Module, Scalar, ScalarKind, ShaderStage, Statement,
    TypeInner, UnaryOperator, VectorSize,
    back::wgsl::{WriterFlags, write_string},
    compact::{KeepUnused, compact},
    front::wgsl::parse_str,
    valid::{Capabilities, GlobalUse, ModuleInfo, ValidationFlags, Validator},
};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, hint::black_box, time::Instant};

fn inspect(
    module: &Module,
    info: &ModuleInfo,
    expected: usize,
) -> Result<[usize; 2], &'static str> {
    let stages: Vec<_> = module
        .entry_points
        .iter()
        .map(|e| (e.name.as_str(), e.stage))
        .collect();
    if stages
        != [
            ("rect", ShaderStage::Vertex),
            ("shade", ShaderStage::Fragment),
        ]
        || !module.overrides.is_empty()
    {
        return Err("entry points or overrides");
    }
    let mut slots = [false; 5];
    let mut counts = [0; 2];
    for (handle, var) in module.global_variables.iter() {
        let binding = var.binding.as_ref().ok_or("unbound global")?;
        let index = match (binding.group, binding.binding) {
            (0, 0) => 0,
            (1, b @ 0..=3) => b as usize + 1,
            _ => return Err("unexpected binding"),
        };
        if std::mem::replace(&mut slots[index], true) {
            return Err("duplicate binding");
        }
        let vec4 = |scalar| TypeInner::Vector {
            size: VectorSize::Quad,
            scalar,
        };
        let ty = &module.types[var.ty].inner;
        let matches = match (index, var.space, ty) {
            (0, Uniform, t) => *t == vec4(Scalar::F32),
            (
                1 | 3,
                Handle,
                TypeInner::Image {
                    dim: ImageDimension::D2,
                    arrayed: false,
                    class:
                        ImageClass::Sampled {
                            kind: ScalarKind::Float,
                            multi: false,
                        },
                },
            ) => true,
            (2, Handle, TypeInner::Sampler { comparison: false }) => true,
            (
                4,
                Uniform,
                TypeInner::Array {
                    base,
                    size: ArraySize::Constant(n),
                    stride: 16,
                },
            ) => n.get() == 8 && module.types[*base].inner == vec4(Scalar::U32),
            _ => false,
        };
        if !matches {
            return Err("binding type");
        }
        let read = GlobalUse::READ;
        let none = GlobalUse::empty();
        let uses = [
            info.get_entry_point(0)[handle],
            info.get_entry_point(1)[handle],
        ];
        let allowed = if index == 0 {
            [read, none]
        } else {
            [none, read]
        };
        if uses != allowed {
            return Err("stage use");
        }
        for (count, usage) in counts.iter_mut().zip(uses) {
            *count += usize::from(!usage.is_empty());
        }
    }
    if slots != std::array::from_fn(|i| i < expected) {
        return Err("binding set");
    }
    Ok(counts)
}

/// Evaluate a constant boolean expression in Naga IR, resolving `Literal::Bool`,
/// module-scope `Expression::Constant(h)`, and constant logical ops (`!`, `&&`, `||`).
fn eval_const_bool(
    handle: Handle<Expression>,
    exprs: &Arena<Expression>,
    globals: &Arena<Expression>,
    constants: &Arena<Constant>,
    in_global: bool,
) -> Option<bool> {
    let arena = if in_global { globals } else { exprs };
    match arena[handle] {
        Expression::Literal(Literal::Bool(b)) => Some(b),
        Expression::Constant(ch) => {
            eval_const_bool(constants[ch].init, exprs, globals, constants, true)
        }
        Expression::Unary {
            op: UnaryOperator::LogicalNot,
            expr,
        } => eval_const_bool(expr, exprs, globals, constants, in_global).map(|b| !b),
        Expression::Binary {
            op: BinaryOperator::LogicalAnd,
            left,
            right,
        } => {
            let l = eval_const_bool(left, exprs, globals, constants, in_global);
            if l == Some(false) {
                return Some(false);
            }
            let r = eval_const_bool(right, exprs, globals, constants, in_global);
            if r == Some(false) {
                return Some(false);
            }
            match (l, r) {
                (Some(true), Some(true)) => Some(true),
                _ => None,
            }
        }
        Expression::Binary {
            op: BinaryOperator::LogicalOr,
            left,
            right,
        } => {
            let l = eval_const_bool(left, exprs, globals, constants, in_global);
            if l == Some(true) {
                return Some(true);
            }
            let r = eval_const_bool(right, exprs, globals, constants, in_global);
            if r == Some(true) {
                return Some(true);
            }
            match (l, r) {
                (Some(false), Some(false)) => Some(false),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Recursively prune constant `if false { ... }` / `if true { ... }` branches (including
/// `const` symbols and const logical ops) from a Naga IR block before `compact()`.
fn prune_block(
    block: &mut Block,
    exprs: &Arena<Expression>,
    globals: &Arena<Expression>,
    constants: &Arena<Constant>,
) {
    let old = std::mem::take(block);
    let mut out = Block::new();
    for (stmt, span) in old.span_into_iter() {
        match stmt {
            Statement::If {
                condition,
                mut accept,
                mut reject,
            } => {
                prune_block(&mut accept, exprs, globals, constants);
                prune_block(&mut reject, exprs, globals, constants);
                match eval_const_bool(condition, exprs, globals, constants, false) {
                    Some(false) => {
                        for (s, sp) in reject.span_into_iter() {
                            out.push(s, sp);
                        }
                    }
                    Some(true) => {
                        for (s, sp) in accept.span_into_iter() {
                            out.push(s, sp);
                        }
                    }
                    None => {
                        out.push(
                            Statement::If {
                                condition,
                                accept,
                                reject,
                            },
                            span,
                        );
                    }
                }
            }
            Statement::Block(mut inner) => {
                prune_block(&mut inner, exprs, globals, constants);
                out.push(Statement::Block(inner), span);
            }
            Statement::Loop {
                mut body,
                mut continuing,
                break_if,
            } => {
                prune_block(&mut body, exprs, globals, constants);
                prune_block(&mut continuing, exprs, globals, constants);
                out.push(
                    Statement::Loop {
                        body,
                        continuing,
                        break_if,
                    },
                    span,
                );
            }
            Statement::Switch {
                selector,
                mut cases,
            } => {
                for case in &mut cases {
                    prune_block(&mut case.body, exprs, globals, constants);
                }
                out.push(Statement::Switch { selector, cases }, span);
            }
            other => out.push(other, span),
        }
    }
    *block = out;
}

fn prune_const_branches(module: &mut Module) {
    let globals = &module.global_expressions;
    let constants = &module.constants;
    for (_, func) in module.functions.iter_mut() {
        prune_block(&mut func.body, &func.expressions, globals, constants);
    }
    for ep in &mut module.entry_points {
        prune_block(
            &mut ep.function.body,
            &ep.function.expressions,
            globals,
            constants,
        );
    }
}

#[derive(Clone, Debug)]
struct WgslToken<'a> {
    text: &'a str,
    start: usize,
    end: usize,
    brace_depth: usize,
}

fn tokenize_wgsl(source: &str) -> Vec<WgslToken<'_>> {
    let bytes = source.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0usize;
    let mut brace_depth = 0usize;
    while i < bytes.len() {
        if bytes[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'/') {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
            let mut depth = 1usize;
            i += 2;
            while i < bytes.len() && depth > 0 {
                if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
                    depth += 1;
                    i += 2;
                } else if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            continue;
        }
        let ch = source[i..].chars().next().unwrap();
        if ch.is_alphanumeric() || ch == '_' {
            let start = i;
            while i < bytes.len() {
                let c = source[i..].chars().next().unwrap();
                if c.is_alphanumeric() || c == '_' {
                    i += c.len_utf8();
                } else {
                    break;
                }
            }
            tokens.push(WgslToken {
                text: &source[start..i],
                start,
                end: i,
                brace_depth,
            });
        } else {
            let start = i;
            i += ch.len_utf8();
            if ch == '}' {
                brace_depth = brace_depth.saturating_sub(1);
            }
            tokens.push(WgslToken {
                text: &source[start..i],
                start,
                end: i,
                brace_depth,
            });
            if ch == '{' {
                brace_depth += 1;
            }
        }
    }
    tokens
}

fn is_wgsl_ident(tok: &str) -> bool {
    let mut chars = tok.chars();
    match chars.next() {
        Some(c) => (c.is_alphabetic() || c == '_') && tok != "true" && tok != "false",
        None => false,
    }
}

fn parse_bool_literal(tok: &str) -> Option<bool> {
    match tok {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

/// Discover top-level `const <NAME> (: bool)? = <true|false>;` flags and determine whether
/// each flag is strictly used as a direct `if <NAME> {` / `if (<NAME>) {` branch guard.
fn analyze_const_bool_flags(
    source: &str,
) -> (HashMap<String, (usize, usize)>, HashMap<String, bool>) {
    let tokens = tokenize_wgsl(source);
    let mut flags = HashMap::new();
    let mut decl_tok_indices = std::collections::HashSet::new();

    for t in 0..tokens.len() {
        if tokens[t].brace_depth != 0 || tokens[t].text != "const" {
            continue;
        }
        if t + 4 >= tokens.len() || !is_wgsl_ident(tokens[t + 1].text) {
            continue;
        }
        let lit_tok = if t + 6 < tokens.len()
            && tokens[t + 2].text == ":"
            && tokens[t + 3].text == "bool"
            && tokens[t + 4].text == "="
            && tokens[t + 6].text == ";"
            && parse_bool_literal(tokens[t + 5].text).is_some()
        {
            &tokens[t + 5]
        } else if tokens[t + 2].text == "="
            && tokens[t + 4].text == ";"
            && parse_bool_literal(tokens[t + 3].text).is_some()
        {
            &tokens[t + 3]
        } else {
            continue;
        };
        flags.insert(tokens[t + 1].text.to_owned(), (lit_tok.start, lit_tok.end));
        decl_tok_indices.insert(t + 1);
    }

    let mut ast_linear = HashMap::with_capacity(flags.len());
    for name in flags.keys() {
        let mut linear = true;
        for (k, tok) in tokens.iter().enumerate() {
            if tok.text != name || decl_tok_indices.contains(&k) {
                continue;
            }
            let direct_if = (k >= 1
                && k + 1 < tokens.len()
                && tokens[k - 1].text == "if"
                && tokens[k + 1].text == "{")
                || (k >= 2
                    && k + 2 < tokens.len()
                    && tokens[k - 2].text == "if"
                    && tokens[k - 1].text == "("
                    && tokens[k + 1].text == ")"
                    && tokens[k + 2].text == "{");
            if !direct_if {
                linear = false;
                break;
            }
        }
        ast_linear.insert(name.clone(), linear);
    }
    (flags, ast_linear)
}

fn substitute_const_bool_flags(
    source: &str,
    decls: &HashMap<String, (usize, usize)>,
    flags: &[(&str, bool)],
) -> Result<String, &'static str> {
    let mut by_name: HashMap<&str, (usize, usize, bool)> = HashMap::new();
    for &(name, val) in flags {
        let &(start, end) = decls.get(name).ok_or("unknown flag")?;
        by_name.insert(name, (start, end, val));
    }
    let mut edits: Vec<(usize, usize, bool)> = by_name.into_values().collect();
    edits.sort_by(|a, b| b.0.cmp(&a.0));
    let mut out = source.to_owned();
    for (start, end, val) in edits {
        out.replace_range(start..end, if val { "true" } else { "false" });
    }
    Ok(out)
}

fn arena_uses_pack_unpack_f16(exprs: &Arena<Expression>) -> bool {
    exprs.iter().any(|(_, expr)| {
        matches!(
            expr,
            Expression::Math {
                fun: MathFunction::Pack2x16float | MathFunction::Unpack2x16float,
                ..
            }
        )
    })
}

fn module_uses_pack_unpack_f16(module: &Module) -> bool {
    arena_uses_pack_unpack_f16(&module.global_expressions)
        || module
            .functions
            .iter()
            .any(|(_, func)| arena_uses_pack_unpack_f16(&func.expressions))
        || module
            .entry_points
            .iter()
            .any(|ep| arena_uses_pack_unpack_f16(&ep.function.expressions))
}

/// Pre-parsed and authoring-validated base shader template. Cooking a variant from it skips
/// the parse and the first validation.
struct CompiledTemplate {
    source: String,
    module: Module,
    flags: HashMap<String, (usize, usize)>,
    ast_linear_flags: HashMap<String, bool>,
}

/// Set a named module-scope `const <name>: bool` in a cloned Naga `Module` before pruning.
fn set_const_bool(module: &mut Module, name: &str, value: bool) -> bool {
    for (_, c) in module.constants.iter() {
        if c.name.as_deref() == Some(name) {
            let init = c.init;
            if let Expression::Literal(Literal::Bool(b)) = &mut module.global_expressions[init] {
                *b = value;
                return true;
            }
        }
    }
    false
}

/// Legacy AST-only baseline cook (fresh Validator per call, pre+post compact validations,
/// no WGSL string re-serialization) for apples-to-apples comparison with `cook_template_variant`.
fn cook_legacy_ast(source: &str, expected: usize) -> Result<([usize; 2], usize), &'static str> {
    let mut validator = Validator::new(ValidationFlags::all(), Capabilities::empty());
    let mut module = parse_str(source).map_err(|_| "parse")?;
    validator
        .validate(&module)
        .map_err(|_| "pre-prune validation")?;
    compact(&mut module, KeepUnused::No);
    let info = validator
        .validate(&module)
        .map_err(|_| "post-compact validation")?;
    let counts = inspect(&module, &info, expected)?;
    let ir_nodes = module.functions.len()
        + module.global_variables.len()
        + module.types.len()
        + module.constants.len();
    Ok((counts, ir_nodes))
}

/// Legacy baseline cook (fresh Validator per call, 2 validations, WGSL emit, no AST pruning, no cache).
fn cook_legacy(source: &str, expected: usize) -> Result<([usize; 2], usize), &'static str> {
    let mut validator = Validator::new(ValidationFlags::all(), Capabilities::empty());
    let mut module = parse_str(source).map_err(|_| "parse")?;
    validator
        .validate(&module)
        .map_err(|_| "pre-prune validation")?;
    compact(&mut module, KeepUnused::No);
    let info = validator
        .validate(&module)
        .map_err(|_| "post-compact validation")?;
    let counts = inspect(&module, &info, expected)?;
    let emitted = write_string(&module, &info, WriterFlags::empty()).map_err(|_| "emit")?;
    Ok((counts, emitted.len()))
}

struct ShaderCooker {
    validator: Validator,
    f16_validator: Validator,
    cache: HashMap<[u8; 32], ([usize; 2], usize, String)>,
}

impl ShaderCooker {
    fn new() -> Self {
        Self {
            validator: Validator::new(ValidationFlags::all(), Capabilities::empty()),
            f16_validator: Validator::new(
                ValidationFlags::all(),
                Capabilities::SHADER_FLOAT16_IN_FLOAT32,
            ),
            cache: HashMap::new(),
        }
    }

    /// Parse and validate an authoring base template ONCE (catching all dead-branch errors).
    fn compile_template(&mut self, source: &str) -> Result<CompiledTemplate, &'static str> {
        let module = parse_str(source).map_err(|_| "parse")?;
        self.validator
            .validate(&module)
            .map_err(|_| "pre-prune validation")?;
        let (flags, ast_linear_flags) = analyze_const_bool_flags(source);
        Ok(CompiledTemplate {
            source: source.to_owned(),
            module,
            flags,
            ast_linear_flags,
        })
    }

    fn prepare_template_module(
        &mut self,
        template: &CompiledTemplate,
        flags: &[(&str, bool)],
    ) -> Result<Module, &'static str> {
        let mut needs_reparse = false;
        for &(name, _) in flags {
            if !template.flags.contains_key(name) {
                return Err("unknown flag");
            }
            if !template.ast_linear_flags.get(name).copied().unwrap_or(false) {
                needs_reparse = true;
            }
        }
        let mut module = if needs_reparse {
            let substituted =
                substitute_const_bool_flags(&template.source, &template.flags, flags)?;
            let parsed = parse_str(&substituted).map_err(|_| "parse")?;
            self.validator
                .validate(&parsed)
                .map_err(|_| "pre-prune validation")?;
            parsed
        } else {
            let mut m = template.module.clone();
            for &(name, val) in flags {
                if !set_const_bool(&mut m, name, val) {
                    return Err("unknown flag");
                }
            }
            m
        };
        prune_const_branches(&mut module);
        compact(&mut module, KeepUnused::No);
        Ok(module)
    }

    /// Uncached variant cook from a pre-validated template (`clone` + const specialize or
    /// source-level const substitution before `parse_str` for derived/negated expressions +
    /// `prune_const_branches` + `compact` + post-prune `validate` + `inspect`).
    fn cook_template_variant(
        &mut self,
        template: &CompiledTemplate,
        flags: &[(&str, bool)],
        expected: usize,
    ) -> Result<([usize; 2], usize), &'static str> {
        let module = self.prepare_template_module(template, flags)?;
        let info = self
            .validator
            .validate(&module)
            .map_err(|_| "post-compact validation")?;
        let counts = inspect(&module, &info, expected)?;
        let ir_nodes = module.functions.len()
            + module.global_variables.len()
            + module.types.len()
            + module.constants.len();
        Ok((counts, ir_nodes))
    }

    /// Uncached variant cook from a pre-validated template with full WGSL `write_string` serialization, matching
    /// `cook_legacy`'s emitted WGSL artifact for strictly apples-to-apples serialized benchmarking.
    fn cook_template_variant_wgsl(
        &mut self,
        template: &CompiledTemplate,
        flags: &[(&str, bool)],
        expected: usize,
    ) -> Result<([usize; 2], usize, String), &'static str> {
        let module = self.prepare_template_module(template, flags)?;
        let info = self
            .validator
            .validate(&module)
            .map_err(|_| "post-compact validation")?;
        let counts = inspect(&module, &info, expected)?;
        let emitted = write_string(&module, &info, WriterFlags::empty()).map_err(|_| "emit")?;
        let bytes = emitted.len();
        Ok((counts, bytes, emitted))
    }

    /// Uncached cook from raw WGSL source: ALWAYS validates BEFORE pruning (so authoring
    /// errors inside dead branches are never silently hidden), prunes constant branches,
    /// compacts, validates once post-compact using the reused `Validator`, inspects bindings,
    /// and emits WGSL without panicking.
    fn cook_uncached(
        &mut self,
        source: &str,
        expected: usize,
        prune: bool,
    ) -> Result<([usize; 2], usize, String), &'static str> {
        let mut module = parse_str(source).map_err(|_| "parse")?;
        // Pre-prune validation ensures dead-branch authoring bugs are caught cleanly!
        self.validator
            .validate(&module)
            .map_err(|_| "pre-prune validation")?;
        if prune {
            prune_const_branches(&mut module);
        }
        compact(&mut module, KeepUnused::No);
        let info = self
            .validator
            .validate(&module)
            .map_err(|_| "post-compact validation")?;
        let counts = inspect(&module, &info, expected)?;
        let emitted = write_string(&module, &info, WriterFlags::empty()).map_err(|_| "emit")?;
        let bytes = emitted.len();
        Ok((counts, bytes, emitted))
    }

    /// Cached cook keyed by SHA-256 of (prune, expected, source).
    fn cook(
        &mut self,
        source: &str,
        expected: usize,
        prune: bool,
    ) -> Result<([usize; 2], usize), &'static str> {
        let mut hasher = Sha256::new();
        hasher.update([u8::from(prune)]);
        hasher.update((expected as u64).to_le_bytes());
        hasher.update(source.as_bytes());
        let key: [u8; 32] = hasher.finalize().into();
        if let Some((counts, bytes, _)) = self.cache.get(&key) {
            return Ok((*counts, *bytes));
        }
        let (counts, bytes, emitted) = self.cook_uncached(source, expected, prune)?;
        self.cache.insert(key, (counts, bytes, emitted));
        Ok((counts, bytes))
    }

    /// Validate a WGSL shader reusing `self.validator` (`Capabilities::empty()` by default;
    /// `allow_f16_in_f32` opt-in strictly for `pack2x16float` shaders such as `fog.wgsl`).
    fn validate_wgsl(&mut self, name: &str, source: &str, allow_f16_in_f32: bool) -> (usize, usize) {
        let module = parse_str(source).unwrap_or_else(|e| {
            panic!("WGSL parse failed for {name}: {}", e.emit_to_string(source))
        });
        let validator = if allow_f16_in_f32 {
            &mut self.f16_validator
        } else {
            &mut self.validator
        };
        validator
            .validate(&module)
            .unwrap_or_else(|e| panic!("WGSL validation failed for {name}: {e:?}"));
        (module.entry_points.len(), module.global_variables.len())
    }
}

pub fn try_validate_wgsl_dir(dir: &std::path::Path) -> Result<Vec<(String, usize, usize)>, String> {
    let mut cooker = ShaderCooker::new();
    let rd = std::fs::read_dir(dir).map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
    let mut files: Vec<_> = rd
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("wgsl"))
        .collect();
    files.sort();
    if files.is_empty() {
        return Err(format!("no .wgsl files found in {}", dir.display()));
    }
    let mut validated = Vec::with_capacity(files.len());
    for path in files {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let src = std::fs::read_to_string(&path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let module = parse_str(&src)
            .map_err(|e| format!("WGSL parse failed for {name}: {}", e.emit_to_string(&src)))?;
        let allow_f16 = module_uses_pack_unpack_f16(&module);
        let validator = if allow_f16 {
            &mut cooker.f16_validator
        } else {
            &mut cooker.validator
        };
        validator
            .validate(&module)
            .map_err(|e| format!("WGSL validation failed for {name}: {e:?}"))?;
        validated.push((name, module.entry_points.len(), module.global_variables.len()));
    }
    Ok(validated)
}

pub fn run() {
    let overlay = |gate: &str| {
        let branch = if gate.is_empty() {
            String::new()
        } else {
            format!("if {gate} {{ color *= dissolve(input.uv); }}")
        };
        include_str!("overlay.wgsl").replace("// optional dissolve", &branch)
    };
    let pruned_src = overlay("");
    let false_src = overlay("false");
    let runtime = overlay("draw[0].x != 0");

    // 1. Demonstrate Naga 30.0.2 baseline behavior (unpruned `if false` keeps 4 bindings)
    //    vs AST-pruned cook (reduces `if false` from 4 -> 3 bindings, 1019 -> 703 B).
    for (case, src, total) in [
        ("pruned", &pruned_src, 3),
        ("literal-false-raw", &false_src, 4),
        ("uniform", &runtime, 5),
    ] {
        let ([vertex, fragment], bytes) = cook_legacy(src, total).unwrap();
        println!("VX4 {case}: vertex={vertex} fragment={fragment} WGSL={bytes} B");
    }
    assert_eq!(cook_legacy(&false_src, 3), Err("binding set"));

    let mut cooker = ShaderCooker::new();
    let ([pv, pf], pbytes) = cooker.cook(&pruned_src, 3, true).unwrap();
    let ([fv, ff], fbytes) = cooker.cook(&false_src, 3, true).unwrap();
    assert_eq!(([pv, pf], pbytes), ([1, 2], 703));
    assert_eq!(([fv, ff], fbytes), ([1, 2], 703));
    println!("VX4 literal-false-ast-pruned: vertex={fv} fragment={ff} WGSL={fbytes} B (was 4 bindings / 1019 B)");

    // Verify Expression::Constant(h) & const logical ops pruning (PROTO-H02).
    let const_false_src = format!(
        "const ENABLE_DISSOLVE: bool = false;\n{}",
        overlay("ENABLE_DISSOLVE")
    );
    let const_not_true_src = format!(
        "const ENABLE_DISSOLVE: bool = true;\n{}",
        overlay("!ENABLE_DISSOLVE")
    );
    let ([cv, cf], cbytes) = cooker.cook(&const_false_src, 3, true).unwrap();
    assert_eq!([cv, cf], [1, 2]);
    assert!(cbytes < 800, "expected pruned WGSL < 800 B, got {cbytes} B");
    let ([nv, nf], nbytes) = cooker.cook(&const_not_true_src, 3, true).unwrap();
    assert_eq!([nv, nf], [1, 2]);
    assert!(nbytes < 800, "expected pruned WGSL < 800 B, got {nbytes} B");
    println!("VX4 const-symbol-ast-pruned: vertex={cv} fragment={cf} WGSL={cbytes} B");

    // Verify negative controls on the reused cooker, including authoring errors inside `if false`!
    assert_eq!(
        cooker.cook(&runtime.replace("vec4<u32>", "vec4<i32>"), 5, true),
        Err("binding type")
    );
    assert_eq!(
        cooker.cook(
            &runtime.replace("return color;", "return color * scale_bias;"),
            5,
            true
        ),
        Err("stage use")
    );
    let bad_dead_branch = include_str!("overlay.wgsl").replace(
        "// optional dissolve",
        "if false { color += vec4<u32>(1u); }",
    );
    assert_eq!(
        cooker.cook_uncached(&bad_dead_branch, 3, true).err(),
        Some("parse"),
        "the parser must reject a type error inside `if false`"
    );
    // This one parses. Only the validation before pruning can still see it.
    assert_eq!(
        cooker
            .cook_uncached(&overlay("false && (color.r + vec4<u32>(1u).x > 0.0)"), 3, true)
            .err(),
        Some("pre-prune validation")
    );
    println!(
        "VX4 rejected missing layout binding, changed UBO type, unexpected fragment read, bad dead branch (parse and pre-prune validation)"
    );

    // 2. Validate ALL 11 transfer WGSL shaders (glyphs in two orientations) through Naga 30.0.2 with Capabilities::empty()
    //    (explicit SHADER_FLOAT16_IN_FLOAT32 opt-in strictly for fog.wgsl's pack2x16float).
    let glyphs_tmpl = include_str!("../../transfer/src/bin/glyphs.wgsl");
    let glyphs_xy = glyphs_tmpl
        .replace("ATLAS_TYPE", "texture_2d")
        .replace("ATLAS_TEXEL", "xy")
        .replace("ATLAS_UV", "uv");
    let glyphs_xz = glyphs_tmpl
        .replace("ATLAS_TYPE", "texture_3d")
        .replace("ATLAS_TEXEL", "vec3u(xy.x, 0u, xy.y)")
        .replace("ATLAS_UV", "vec3f(uv.x, 0.5, uv.y)");
    let shaders: [(&str, &str, bool); 11] = [
        ("bloom.wgsl", include_str!("../../transfer/src/bloom.wgsl"), false),
        ("animation.wgsl", include_str!("../../transfer/src/bin/animation.wgsl"), false),
        ("cartography.wgsl", include_str!("../../transfer/src/bin/cartography.wgsl"), false),
        ("fog.wgsl", include_str!("../../transfer/src/bin/fog.wgsl"), true),
        ("glyphs.wgsl[XY]", &glyphs_xy, false),
        ("glyphs.wgsl[XZ]", &glyphs_xz, false),
        ("glyphs/filter.wgsl", include_str!("../../transfer/src/bin/glyphs/filter.wgsl"), false),
        ("grid.wgsl", include_str!("../../transfer/src/bin/grid.wgsl"), false),
        ("hud.wgsl", include_str!("../../transfer/src/bin/hud.wgsl"), false),
        ("material.wgsl", include_str!("../../transfer/src/bin/material.wgsl"), false),
        ("receiver.wgsl", include_str!("../../transfer/src/bin/receiver.wgsl"), false),
    ];
    for (name, src, allow_f16) in shaders {
        let (eps, globals) = cooker.validate_wgsl(name, src, allow_f16);
        println!("Naga 30.0.2 validated {name}: entry_points={eps} globals={globals}");
    }

    // 3. Cook times for the same three variants on every arm, 32 repetitions each:
    //    - legacy: fresh Validator per call, 2 validations + WGSL emit, no pruning
    //    - cold template: compiles the template again for every cook
    //    - warm template, uncached variant: bills each template compile once per batch, then
    //      clone + specialize + prune + compact + 1 validation for every cook
    //    - cached: content-addressed cache, 3 misses and 93 hits
    let tmpl_const = cooker.compile_template(&const_false_src).unwrap();
    let tmpl_runtime = cooker.compile_template(&runtime).unwrap();
    // Verify template-cooked variants produce exact expected binding counts AND identical serialized WGSL.
    let (tv_false_cnt, tv_false_len, tv_false_wgsl) = cooker
        .cook_template_variant_wgsl(&tmpl_const, &[("ENABLE_DISSOLVE", false)], 3)
        .unwrap();
    let (uncached_cnt, uncached_len, uncached_wgsl) =
        cooker.cook_uncached(&const_false_src, 3, true).unwrap();
    assert_eq!(tv_false_cnt, [1, 2]);
    assert_eq!(
        (tv_false_cnt, tv_false_len, tv_false_wgsl),
        (uncached_cnt, uncached_len, uncached_wgsl)
    );
    assert_eq!(
        cooker
            .cook_template_variant_wgsl(&tmpl_const, &[("ENABLE_DISSOLVE", true)], 4)
            .unwrap()
            .0,
        [1, 3]
    );
    assert_eq!(
        cooker
            .cook_template_variant_wgsl(&tmpl_runtime, &[], 5)
            .unwrap()
            .0,
        [1, 4]
    );

    let const_true_src = const_false_src.replace("bool = false", "bool = true");
    assert_ne!(const_true_src, const_false_src);
    cook_bench(&const_false_src, &const_true_src, &runtime);
}

/// Only the printed label reads this. A time never fails the probe.
const SAVINGS_TARGET_PCT: f64 = 70.0;

fn label(cut_pct: f64) -> &'static str {
    if cut_pct >= SAVINGS_TARGET_PCT {
        "meets target"
    } else {
        "below target"
    }
}

fn cook_bench(const_false_src: &str, const_true_src: &str, runtime: &str) {
    const REPS: usize = 32;
    const ROUNDS: usize = 5;
    // Without pruning, a false constant keeps the binding that it guards.
    let legacy_batch = [(const_false_src, 4), (const_true_src, 4), (runtime, 5)];
    let pruned_batch = [(const_false_src, 3), (const_true_src, 4), (runtime, 5)];
    let variants = |cooker: &mut ShaderCooker, off: &CompiledTemplate, rt: &CompiledTemplate, emit| {
        for (template, flags, expected) in [
            (off, &[("ENABLE_DISSOLVE", false)][..], 3),
            (off, &[("ENABLE_DISSOLVE", true)][..], 4),
            (rt, &[][..], 5),
        ] {
            if emit {
                black_box(cooker.cook_template_variant_wgsl(template, flags, expected).unwrap());
            } else {
                black_box(cooker.cook_template_variant(template, flags, expected).unwrap());
            }
        }
    };
    let time = |work: &mut dyn FnMut()| {
        let start = Instant::now();
        work();
        start.elapsed().as_secs_f64() * 1e6
    };
    for emit in [false, true] {
        // Best of alternating rounds, so a busy moment cannot hit one arm alone.
        let mut best = [f64::INFINITY; 4];
        for _ in 0..ROUNDS {
            let mut cooker = ShaderCooker::new();
            let mut cached = ShaderCooker::new();
            let times = [
                time(&mut || {
                    for _ in 0..REPS {
                        for (source, expected) in legacy_batch {
                            if emit {
                                black_box(cook_legacy(black_box(source), expected).unwrap());
                            } else {
                                black_box(cook_legacy_ast(black_box(source), expected).unwrap());
                            }
                        }
                    }
                }),
                time(&mut || {
                    for _ in 0..REPS {
                        // One compile for each of the three cooks.
                        black_box(cooker.compile_template(black_box(const_false_src)).unwrap());
                        let off = cooker.compile_template(black_box(const_false_src)).unwrap();
                        let rt = cooker.compile_template(black_box(runtime)).unwrap();
                        variants(&mut cooker, &off, &rt, emit);
                    }
                }),
                time(&mut || {
                    let off = cooker.compile_template(black_box(const_false_src)).unwrap();
                    let rt = cooker.compile_template(black_box(runtime)).unwrap();
                    for _ in 0..REPS {
                        variants(&mut cooker, &off, &rt, emit);
                    }
                }),
                time(&mut || {
                    for _ in 0..REPS {
                        for (source, expected) in pruned_batch {
                            black_box(cached.cook(black_box(source), expected, true).unwrap());
                        }
                    }
                }),
            ];
            assert_eq!(cached.cache.len(), 3, "three misses, then only hits");
            for (b, t) in best.iter_mut().zip(times) {
                *b = b.min(t);
            }
        }
        let [legacy, cold, warm, cached] = best;
        let output = if emit { "WGSL-serialized" } else { "AST-only" };
        println!(
            "VX4 cook bench {output} (96 cooks, 3 variants), baseline=\"standard: parse, validate twice\" {legacy:.1} us"
        );
        for (name, us) in [
            ("cold template", cold),
            ("warm template, uncached variant", warm),
        ] {
            let cut = (1.0 - us / legacy) * 100.0;
            println!("  {name}: {us:.1} us ({cut:+.1}% saved, {})", label(cut));
        }
        if emit {
            println!("  cached, 93 of 96 hits: {cached:.1} us (against uncached cooks, no fair baseline)");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn overlay(gate: &str) -> String {
        let branch = if gate.is_empty() {
            String::new()
        } else {
            format!("if {gate} {{ color *= dissolve(input.uv); }}")
        };
        include_str!("overlay.wgsl").replace("// optional dissolve", &branch)
    }

    #[test]
    fn naga_validates_all_11_transfer_wgsl_shaders() {
        let mut cooker = ShaderCooker::new();
        let glyphs_tmpl = include_str!("../../transfer/src/bin/glyphs.wgsl");
        let glyphs_xy = glyphs_tmpl
            .replace("ATLAS_TYPE", "texture_2d")
            .replace("ATLAS_TEXEL", "xy")
            .replace("ATLAS_UV", "uv");
        let glyphs_xz = glyphs_tmpl
            .replace("ATLAS_TYPE", "texture_3d")
            .replace("ATLAS_TEXEL", "vec3u(xy.x, 0u, xy.y)")
            .replace("ATLAS_UV", "vec3f(uv.x, 0.5, uv.y)");
        let shaders: [(&str, &str, bool, usize, usize); 11] = [
            ("bloom.wgsl", include_str!("../../transfer/src/bloom.wgsl"), false, 4, 1),
            ("animation.wgsl", include_str!("../../transfer/src/bin/animation.wgsl"), false, 2, 4),
            ("cartography.wgsl", include_str!("../../transfer/src/bin/cartography.wgsl"), false, 2, 3),
            ("fog.wgsl", include_str!("../../transfer/src/bin/fog.wgsl"), true, 4, 4),
            ("glyphs.wgsl[XY]", &glyphs_xy, false, 2, 3),
            ("glyphs.wgsl[XZ]", &glyphs_xz, false, 2, 3),
            ("glyphs/filter.wgsl", include_str!("../../transfer/src/bin/glyphs/filter.wgsl"), false, 2, 3),
            ("grid.wgsl", include_str!("../../transfer/src/bin/grid.wgsl"), false, 2, 2),
            ("hud.wgsl", include_str!("../../transfer/src/bin/hud.wgsl"), false, 2, 5),
            ("material.wgsl", include_str!("../../transfer/src/bin/material.wgsl"), false, 3, 1),
            ("receiver.wgsl", include_str!("../../transfer/src/bin/receiver.wgsl"), false, 2, 4),
        ];
        for (name, src, allow_f16, exp_eps, exp_globals) in shaders {
            let (eps, globals) = cooker.validate_wgsl(name, src, allow_f16);
            assert_eq!(eps, exp_eps, "unexpected entry_points for {name}");
            assert_eq!(globals, exp_globals, "unexpected globals for {name}");
        }
    }

    #[test]
    fn whole_probe_passes_and_a_slow_time_is_only_a_label() {
        assert_eq!(label(SAVINGS_TARGET_PCT), "meets target");
        assert_eq!(label(-10.0), "below target");
        // The bindings, WGSL and cache checks inside must hold at any speed.
        run();
    }

    #[test]
    fn negative_wgsl_validation_controls() {
        let mut cooker = ShaderCooker::new();
        let false_src = overlay("false");
        let runtime = overlay("draw[0].x != 0");

        assert_eq!(cook_legacy(&false_src, 3), Err("binding set"));
        assert_eq!(cook_legacy_ast(&false_src, 3), Err("binding set"));
        assert_eq!(cooker.cook(&false_src, 3, false), Err("binding set"));
        assert_eq!(
            cooker.cook(&runtime.replace("vec4<u32>", "vec4<i32>"), 5, true),
            Err("binding type")
        );
        assert_eq!(
            cooker.cook(
                &runtime.replace("return color;", "return color * scale_bias;"),
                5,
                true
            ),
            Err("stage use")
        );
        assert_eq!(cooker.cook("not valid wgsl", 3, true), Err("parse"));

        let bad_dead_branch = overlay("false && (color.r + vec4<u32>(1u).x > 0.0)");
        assert_eq!(
            cooker.cook_uncached(&bad_dead_branch, 3, true),
            Err("pre-prune validation")
        );
        assert_eq!(
            cooker.compile_template(&bad_dead_branch).err(),
            Some("pre-prune validation")
        );
    }

    #[test]
    fn vx4_ast_pruning_and_serialized_wgsl_parity() {
        let mut cooker = ShaderCooker::new();
        let pruned_src = overlay("");
        let false_src = overlay("false");
        let runtime = overlay("draw[0].x != 0");

        let (p_cnt, p_bytes, p_wgsl) = cooker.cook_uncached(&pruned_src, 3, true).unwrap();
        let (f_cnt, f_bytes, f_wgsl) = cooker.cook_uncached(&false_src, 3, true).unwrap();
        assert_eq!((p_cnt, p_bytes), ([1, 2], 703));
        assert_eq!((f_cnt, f_bytes), ([1, 2], 703));
        assert_eq!(f_wgsl, p_wgsl);

        let nested_src = format!(
            "const ENABLE_DISSOLVE: bool = true;\n{}",
            include_str!("overlay.wgsl").replace(
                "// optional dissolve",
                "if ENABLE_DISSOLVE { if draw[0].x != 0 { color *= dissolve(input.uv); } }",
            )
        );
        let const_or_src = format!(
            "const A: bool = false;\nconst B: bool = true;\nconst C: bool = !B || A;\n{}",
            overlay("C")
        );
        let const_false_src = format!(
            "const ENABLE_DISSOLVE: bool = false;\n{}",
            overlay("ENABLE_DISSOLVE")
        );
        let (c_cnt, c_bytes, c_wgsl) = cooker.cook_uncached(&const_false_src, 3, true).unwrap();
        let (o_cnt, o_bytes) = cooker.cook(&const_or_src, 3, true).unwrap();
        assert_eq!((c_cnt, c_bytes), ([1, 2], 741));
        assert_eq!(o_cnt, [1, 2]);
        assert!(o_bytes < 800);

        let tmpl = cooker.compile_template(&nested_src).unwrap();
        let (tv_cnt, tv_bytes, tv_wgsl) = cooker
            .cook_template_variant_wgsl(&tmpl, &[("ENABLE_DISSOLVE", false)], 3)
            .unwrap();
        assert_eq!((tv_cnt, tv_bytes, tv_wgsl), (c_cnt, c_bytes, c_wgsl));

        let (tv_on_cnt, tv_on_bytes, tv_on_wgsl) = cooker
            .cook_template_variant_wgsl(&tmpl, &[("ENABLE_DISSOLVE", true)], 5)
            .unwrap();
        let (rt_cnt, rt_bytes, rt_wgsl) = cooker.cook_uncached(&nested_src, 5, true).unwrap();
        assert_eq!(tv_on_cnt, [1, 4]);
        assert_eq!((tv_on_cnt, tv_on_bytes, tv_on_wgsl), (rt_cnt, rt_bytes, rt_wgsl));
        assert_eq!(cooker.cook(&runtime, 5, true).unwrap().0, [1, 4]);
    }

    #[test]
    fn vx4_cache_key_isolates_prune_and_expected_counts() {
        let mut cooker = ShaderCooker::new();
        let false_src = overlay("false");
        assert_eq!(cooker.cook(&false_src, 4, false).unwrap(), ([1, 3], 1019));
        assert_eq!(cooker.cook(&false_src, 3, true).unwrap(), ([1, 2], 703));
        assert_eq!(cooker.cook(&false_src, 3, false), Err("binding set"));
        assert_eq!(cooker.cache.len(), 2);
        // Repeat hit returns exact cached result without inserting a new entry.
        assert_eq!(cooker.cook(&false_src, 3, true).unwrap(), ([1, 2], 703));
        assert_eq!(cooker.cache.len(), 2);
    }

    #[test]
    fn vx4_template_variant_matches_legacy_ast_and_wgsl_counts() {
        let mut cooker = ShaderCooker::new();
        let const_src = format!(
            "const ENABLE_DISSOLVE: bool = false;\n{}",
            overlay("ENABLE_DISSOLVE")
        );
        let runtime = overlay("draw[0].x != 0");
        let tmpl_const = cooker.compile_template(&const_src).unwrap();
        let tmpl_rt = cooker.compile_template(&runtime).unwrap();

        assert_eq!(
            cooker.cook_template_variant(&tmpl_const, &[("ENABLE_DISSOLVE", false)], 3).unwrap().0,
            cook_legacy_ast(&overlay(""), 3).unwrap().0
        );
        assert_eq!(
            cooker.cook_template_variant(&tmpl_const, &[("ENABLE_DISSOLVE", true)], 4).unwrap().0,
            cook_legacy_ast(&overlay("true"), 4).unwrap().0
        );
        assert_eq!(
            cooker.cook_template_variant(&tmpl_rt, &[], 5).unwrap().0,
            cook_legacy(&runtime, 5).unwrap().0
        );
    }

    #[test]
    fn vx4_template_variant_substitutes_negated_and_derived_consts_before_parse() {
        let mut cooker = ShaderCooker::new();
        let neg_src = format!(
            "const ENABLE_A: bool = true;\n{}",
            include_str!("overlay.wgsl").replace(
                "// optional dissolve",
                "if !ENABLE_A { color *= dissolve(input.uv); }\n    if ENABLE_A { color *= dissolve(input.uv) + vec4<f32>(f32(draw[0].x) * 0.001); }",
            )
        );
        let tmpl_neg = cooker.compile_template(&neg_src).unwrap();

        let (off_cnt, _, off_wgsl) = cooker
            .cook_template_variant_wgsl(&tmpl_neg, &[("ENABLE_A", false)], 4)
            .unwrap();
        let expected_off = cooker
            .cook_uncached(&neg_src.replace("const ENABLE_A: bool = true;", "const ENABLE_A: bool = false;"), 4, true)
            .unwrap();
        assert_eq!(off_cnt, [1, 3]);
        assert!(off_wgsl.contains("noise"), "live !ENABLE_A branch must retain noise binding");
        assert!(!off_wgsl.contains("draw"), "dead ENABLE_A branch must be pruned");
        assert_eq!(off_wgsl, expected_off.2);

        let (on_cnt, _, on_wgsl) = cooker
            .cook_template_variant_wgsl(&tmpl_neg, &[("ENABLE_A", true)], 5)
            .unwrap();
        let expected_on = cooker.cook_uncached(&neg_src, 5, true).unwrap();
        assert_eq!(on_cnt, [1, 4]);
        assert!(on_wgsl.contains("draw"), "live ENABLE_A branch must retain draw binding");
        assert_eq!(on_wgsl, expected_on.2);

        let derived_src = format!(
            "const ENABLE_A: bool = true;\nconst NEG_A: bool = !ENABLE_A;\n{}",
            include_str!("overlay.wgsl").replace(
                "// optional dissolve",
                "if NEG_A { color *= dissolve(input.uv); }\n    if ENABLE_A { color *= dissolve(input.uv) + vec4<f32>(f32(draw[0].x) * 0.001); }",
            )
        );
        let tmpl_derived = cooker.compile_template(&derived_src).unwrap();

        let (d_off_cnt, _, d_off_wgsl) = cooker
            .cook_template_variant_wgsl(&tmpl_derived, &[("ENABLE_A", false)], 4)
            .unwrap();
        let d_exp_off = cooker
            .cook_uncached(&derived_src.replace("const ENABLE_A: bool = true;", "const ENABLE_A: bool = false;"), 4, true)
            .unwrap();
        assert_eq!(d_off_cnt, [1, 3]);
        assert!(d_off_wgsl.contains("noise"), "live const NEG_A = !ENABLE_A branch must remain live");
        assert!(!d_off_wgsl.contains("draw"), "dead ENABLE_A branch must be pruned");
        assert_eq!(d_off_wgsl, d_exp_off.2);

        let (d_on_cnt, _, d_on_wgsl) = cooker
            .cook_template_variant_wgsl(&tmpl_derived, &[("ENABLE_A", true)], 5)
            .unwrap();
        let d_exp_on = cooker.cook_uncached(&derived_src, 5, true).unwrap();
        assert_eq!(d_on_cnt, [1, 4]);
        assert!(d_on_wgsl.contains("draw"));
        assert_eq!(d_on_wgsl, d_exp_on.2);

        // AST-only variant method must agree too.
        assert_eq!(
            cooker.cook_template_variant(&tmpl_derived, &[("ENABLE_A", false)], 4).unwrap().0,
            [1, 3]
        );
    }

    #[test]
    fn vx4_template_variant_rejects_unknown_flags() {
        let mut cooker = ShaderCooker::new();
        let const_src = format!(
            "const ENABLE_A: bool = true;\nconst NEG_A: bool = !ENABLE_A;\n{}",
            overlay("ENABLE_A")
        );
        let tmpl_const = cooker.compile_template(&const_src).unwrap();
        let tmpl_rt = cooker.compile_template(&overlay("draw[0].x != 0")).unwrap();

        assert_eq!(
            cooker.cook_template_variant(&tmpl_const, &[("UNKNOWN_FLAG", false)], 4),
            Err("unknown flag")
        );
        assert_eq!(
            cooker.cook_template_variant_wgsl(&tmpl_const, &[("UNKNOWN_FLAG", false)], 4),
            Err("unknown flag")
        );
        assert_eq!(
            cooker.cook_template_variant(&tmpl_const, &[("NEG_A", true)], 4),
            Err("unknown flag")
        );
        assert_eq!(
            cooker.cook_template_variant_wgsl(&tmpl_rt, &[("ENABLE_A", false)], 5),
            Err("unknown flag")
        );
    }

    #[test]
    fn vx4_ast_math_function_inspection_is_comment_safe() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "m7_shader_ast_f16_{}_{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();

        // 1. Comment mentioning pack2x16float must NOT grant SHADER_FLOAT16_IN_FLOAT32 to quantizeToF16.
        std::fs::write(
            dir.join("comment_trap.wgsl"),
            "// pack2x16float\n@fragment fn fs() -> @location(0) vec4<f32> {\n    let q = quantizeToF16(vec2<f32>(1.0, 2.0));\n    return vec4<f32>(q, 0.0, 1.0);\n}\n",
        )
        .unwrap();
        let err = try_validate_wgsl_dir(&dir).unwrap_err();
        assert!(
            err.contains("comment_trap.wgsl"),
            "comment-only pack2x16float must fail validation for quantizeToF16: {err}"
        );

        // 2. Replace with genuine AST Unpack2x16float + Pack2x16float and a comment-only plain shader.
        std::fs::remove_file(dir.join("comment_trap.wgsl")).unwrap();
        std::fs::write(
            dir.join("comment_only.wgsl"),
            "/* pack2x16float */\n@fragment fn fs() -> @location(0) vec4<f32> { return vec4<f32>(1.0); }\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("unpack_only.wgsl"),
            "@fragment fn fs() -> @location(0) vec4<f32> {\n    let u = unpack2x16float(0x3c003c00u);\n    return vec4<f32>(u, 0.0, 1.0);\n}\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("pack_only.wgsl"),
            "@fragment fn fs() -> @location(0) u32 {\n    return pack2x16float(vec2<f32>(1.0, 2.0));\n}\n",
        )
        .unwrap();

        let validated = try_validate_wgsl_dir(&dir).expect("AST MathFunction inspection should succeed");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(validated.len(), 3);
    }
}
