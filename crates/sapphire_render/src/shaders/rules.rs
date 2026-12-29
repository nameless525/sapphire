//! M7's rules for every shader the renderer ships (package L0): W-01 to W-06 and the constant folding of `fma`.
//! Each reads a program as a device builds it, naga's module and what its validation learned, not a file's text.
//!
//! These tests are the check. `cargo xtask check-wgsl` runs `w_rules`, `cargo xtask check-wgsl-const` runs
//! `const_rules`, and CI runs both with the crate's tests.

use std::collections::BTreeSet;

use sapphire_rhi::wgpu::naga;

use naga::{AddressSpace, Binding, Block, BuiltIn, Expression, Function, Handle, ShaderStage, Span};
use naga::{Module, Statement, TypeInner};

use super::*;
use crate::RenderSettings;
use crate::quality::{TierId, TierTable};

/// A valid module and the text it came from, which its spans point into.
pub(super) struct Checked {
    source: String,
    pub(super) module: Module,
    info: naga::valid::ModuleInfo,
}

/// A program as some device builds it.
pub(super) struct Shipped {
    pub(super) program: Program,
    precision: Precision,
    sources: ShaderSources,
    pub(super) checked: Checked,
}

/// Every program at each precision, by how it reads reflection probes, and with and without its opaque entry.
pub(super) fn shipped() -> impl Iterator<Item = Shipped> {
    // A new way to read probes, or a new choice among the sources, stops the build here: add it to these.
    let reads = match ProbeRead::default() {
        ProbeRead::Faces | ProbeRead::CubeArray => [ProbeRead::Faces, ProbeRead::CubeArray],
    };
    let builds = reads.into_iter().flat_map(|read| {
        [false, true].map(|barycentrics| {
            let ShaderSources { files, read: _, barycentrics: _ } = ShaderSources::compiled_in();
            ShaderSources { files, read, barycentrics }
        })
    });
    builds.flat_map(|sources| {
        let opaque = sources.barycentrics;
        let programs =
            Program::ALL.into_iter().filter(move |program| !opaque || program.opaque_entry().is_some());
        programs.flat_map(move |program| {
            let half = Program::HALF.contains(&program).then_some(Precision::Half);
            let sources = sources.clone();
            [Some(Precision::Full), half]
                .into_iter()
                .flatten()
                .map(move |precision| Shipped::new(program, sources.clone(), precision))
        })
    })
}

/// Where a program breaks a rule, and what to do about it.
struct Violation {
    rule: &'static str,
    /// The entry point, override or variable that breaks it.
    name: String,
    /// A byte of the program's text.
    at: usize,
    what: String,
}

impl Shipped {
    fn new(program: Program, sources: ShaderSources, precision: Precision) -> Self {
        let (module, info) = analysed(program, &sources, precision).expect("a valid program");
        let source = sources.program_at(program, precision);
        Self { program, precision, sources, checked: Checked { source, module, info } }
    }

    fn place(&self, at: usize) -> (ShaderFile, u32) {
        let line = self.checked.source[..at].matches('\n').count() as u32 + 1;
        self.sources.locate(self.program, self.precision, line)
    }

    fn describe(&self, violation: &Violation) -> String {
        let program = match self.precision {
            Precision::Full => self.program.name(),
            Precision::Half => self.program.half_name(),
        };
        let (file, line) = self.place(violation.at);
        format!("{} in {program}, {file}:{line}: `{}` {}", violation.rule, violation.name, violation.what)
    }
}

impl Checked {
    fn entry_points(&self) -> impl Iterator<Item = (&naga::EntryPoint, &naga::valid::FunctionInfo)> {
        let entries = self.module.entry_points.iter().enumerate();
        entries.map(|(index, entry)| (entry, self.info.get_entry_point(index)))
    }

    /// Where the entry point `name` is declared: naga keeps no span for one.
    fn declared(&self, name: &str) -> usize {
        let found = self.source.match_indices(&format!("fn {name}")).find(|(at, found)| {
            !self.source[at + found.len()..].starts_with(|next: char| next.is_alphanumeric() || next == '_')
        });
        found.map_or(0, |(at, _)| at)
    }
}

fn start(span: Span) -> usize {
    span.to_range().map_or(0, |range| range.start)
}

/// Whether every value `expression` is worked out from is one `leaf` takes.
fn made_of(
    expressions: &naga::Arena<Expression>,
    expression: Handle<Expression>,
    leaf: &dyn Fn(&Expression) -> bool,
) -> bool {
    use Expression as E;
    let all = |parts: &[Option<Handle<Expression>>]| {
        parts.iter().flatten().all(|&part| made_of(expressions, part, leaf))
    };
    match expressions[expression] {
        E::Access { base, index } => all(&[Some(base), Some(index)]),
        E::AccessIndex { base: one, .. }
        | E::Splat { value: one, .. }
        | E::Swizzle { vector: one, .. }
        | E::Load { pointer: one }
        | E::Unary { expr: one, .. }
        | E::As { expr: one, .. }
        | E::Relational { argument: one, .. } => all(&[Some(one)]),
        E::Binary { left, right, .. } => all(&[Some(left), Some(right)]),
        E::Select { condition, accept, reject } => all(&[Some(condition), Some(accept), Some(reject)]),
        E::Math { arg, arg1, arg2, arg3, .. } => all(&[Some(arg), arg1, arg2, arg3]),
        E::Compose { ref components, .. } => components.iter().all(|&part| made_of(expressions, part, leaf)),
        ref other => leaf(other),
    }
}

/// Whether a pipeline is made with this value already in it.
fn constant(expression: &Expression) -> bool {
    matches!(
        expression,
        Expression::Literal(_) | Expression::Constant(_) | Expression::Override(_) | Expression::ZeroValue(_)
    )
}

/// One fragment entry point's walk for W-01.
struct Exits<'a> {
    module: &'a Module,
    function: &'a Function,
    /// The variables that may hold another value in the next pixel. `a && b` is one naga makes.
    differing: BTreeSet<Handle<naga::LocalVariable>>,
    early: BTreeSet<usize>,
}

impl Exits<'_> {
    fn differs(&self, value: Handle<Expression>) -> bool {
        !made_of(&self.function.expressions, value, &|leaf| match *leaf {
            Expression::GlobalVariable(global) => {
                self.module.global_variables[global].space == AddressSpace::Uniform
            }
            Expression::LocalVariable(local) => !self.differing.contains(&local),
            ref other => constant(other),
        })
    }

    /// Marks the variable `pointer` leads to.
    fn mark(&mut self, mut pointer: Handle<Expression>) {
        loop {
            pointer = match self.function.expressions[pointer] {
                Expression::Access { base, .. } | Expression::AccessIndex { base, .. } => base,
                Expression::LocalVariable(local) => {
                    self.differing.insert(local);
                    return;
                }
                _ => return,
            };
        }
    }

    /// Whether some pixels only leave `block` by a `break`: those that stay are then some pixels only too.
    fn walk(&mut self, block: &Block, mut per_pixel: bool) -> bool {
        let mut left = false;
        for (statement, span) in block.span_iter() {
            match statement {
                // The return naga adds to a function without a result has no place in the text.
                Statement::Return { .. } if per_pixel && span.is_defined() => {
                    self.early.insert(start(*span));
                }
                Statement::Store { pointer, value }
                    if per_pixel || self.differs(*pointer) || self.differs(*value) =>
                {
                    self.mark(*pointer);
                }
                // A helper may write anything through a pointer.
                Statement::Call { arguments, .. } => {
                    arguments.iter().for_each(|&argument| self.mark(argument));
                }
                Statement::Break => left |= per_pixel,
                Statement::Block(block) => left |= self.walk(block, per_pixel),
                Statement::If { condition, accept, reject } => {
                    let differs = per_pixel || self.differs(*condition);
                    left |= self.walk(accept, differs);
                    left |= self.walk(reject, differs);
                }
                Statement::Switch { selector, cases } => {
                    let differs = per_pixel || self.differs(*selector);
                    // A `break` in a case ends at the switch, where the pixels meet again.
                    for case in cases {
                        self.walk(&case.body, differs);
                    }
                }
                // Pixels leave a loop on different rounds.
                Statement::Loop { body, continuing, .. } => {
                    self.walk(body, true);
                    self.walk(continuing, true);
                }
                _ => {}
            }
            per_pixel |= left;
        }
        left
    }
}

/// W-01: a fragment entry point never returns early under a condition that can differ between pixels. WARP's compiler
/// has crashed on one (docs/conventions.md, "Fragment stages that cut pixels out"). An early return under a constant or
/// a uniform is fine there, and so is a helper function's. naga's own uniformity isn't used: it takes a helper that
/// returns one of two constants for uniform.
///
/// It also refuses some returns that every pixel takes alike: under a uniform read through a helper, a storage buffer's
/// value, `textureDimensions` or `arrayLength`, and any inside a loop, even one with uniform bounds. No shader has one.
fn single_exit(checked: &Checked) -> Vec<Violation> {
    let module = &checked.module;
    let mut violations = Vec::new();
    for entry in module.entry_points.iter().filter(|entry| entry.stage == ShaderStage::Fragment) {
        let function = &entry.function;
        let mut exits = Exits { module, function, differing: BTreeSet::new(), early: BTreeSet::new() };
        // Again until nothing is marked: a variable may take its value from one marked further down.
        loop {
            let marked = exits.differing.len();
            exits.walk(&function.body, false);
            if exits.differing.len() == marked {
                break;
            }
        }
        violations.extend(exits.early.into_iter().map(|at| Violation {
            rule: "W-01",
            name: entry.name.clone(),
            at,
            what: "returns early for some pixels only: set a `var` in the branch and return it once, at the end"
                .to_owned(),
        }));
    }
    violations
}

/// W-02: no pipeline is specialized by an `override`.
fn no_overrides(checked: &Checked) -> Vec<Violation> {
    let overrides = checked.module.overrides.iter().map(|(handle, constant)| Violation {
        rule: "W-02",
        name: constant.name.clone().expect("WGSL names every override"),
        at: start(checked.module.overrides.get_span(handle)),
        what: "is a new override: make a program for each variant instead".to_owned(),
    });
    overrides.collect()
}

/// W-03: no entry point the phone tiers build writes or reads a storage texture. `on_phones` says which they build.
fn no_storage_textures(checked: &Checked, on_phones: &dyn Fn(&str) -> bool) -> Vec<Violation> {
    let module = &checked.module;
    let mut violations = Vec::new();
    // An entry point's uses include those of the functions it calls.
    for (entry, uses) in checked.entry_points().filter(|(entry, _)| on_phones(&entry.name)) {
        for (handle, global) in module.global_variables.iter().filter(|&(handle, _)| !uses[handle].is_empty())
        {
            // An array of them too.
            let mut inner = &module.types[global.ty].inner;
            if let TypeInner::BindingArray { base, .. } = *inner {
                inner = &module.types[base].inner;
            }
            if matches!(inner, TypeInner::Image { class: naga::ImageClass::Storage { .. }, .. }) {
                let texture = global.name.as_deref().unwrap_or("?");
                violations.push(Violation {
                    rule: "W-03",
                    name: entry.name.clone(),
                    at: start(module.global_variables.get_span(handle)),
                    what: format!(
                        "uses the storage texture `{texture}`, and the phone tiers build it: draw to it"
                    ),
                });
            }
        }
    }
    violations
}

// What every device has. wgpu holds a pipeline to all of these but the workgroup's memory.
const LIMITS: wgpu::Limits = sapphire_rhi::FLOOR_LIMITS;
const WORKGROUP: [u32; 3] = [
    LIMITS.max_compute_workgroup_size_x,
    LIMITS.max_compute_workgroup_size_y,
    LIMITS.max_compute_workgroup_size_z,
];
const INVOCATIONS: u32 = LIMITS.max_compute_invocations_per_workgroup;
const WORKGROUP_BYTES: u32 = LIMITS.max_compute_workgroup_storage_size;
const VARYINGS: u32 = LIMITS.max_inter_stage_shader_variables;
const GROUPS: u32 = LIMITS.max_bind_groups;

/// W-04: a workgroup's size and memory. Memory counts as WebGPU counts it: each variable the entry point or a function
/// it calls uses, rounded up to 16 bytes.
fn workgroups_fit(checked: &Checked) -> Vec<Violation> {
    let module = &checked.module;
    let mut layouts = naga::proc::Layouter::default();
    layouts.update(module.to_ctx()).expect("a valid module has layouts");
    let mut violations = Vec::new();
    for (entry, uses) in checked.entry_points().filter(|(entry, _)| entry.stage == ShaderStage::Compute) {
        let (name, at, size) = (&entry.name, checked.declared(&entry.name), entry.workgroup_size);
        let mut refuse = |what| violations.push(Violation { rule: "W-04", name: name.clone(), at, what });
        if entry.workgroup_size_overrides.is_some() {
            refuse(
                "has an override in its workgroup size, which nothing here can check: write it out"
                    .to_owned(),
            );
        } else if size.iter().zip(WORKGROUP).any(|(&size, most)| size > most)
            || size.iter().product::<u32>() > INVOCATIONS
        {
            refuse(format!(
                "has a workgroup of {size:?}: at most {INVOCATIONS} in all, {WORKGROUP:?} by axis"
            ));
        }
        let mut bytes = 0;
        for (handle, global) in module.global_variables.iter() {
            if global.space != AddressSpace::WorkGroup || uses[handle].is_empty() {
                continue;
            }
            if let TypeInner::Array { size: naga::ArraySize::Pending(_), .. } = module.types[global.ty].inner
            {
                refuse("has an override for a length in its workgroup memory: write it out".to_owned());
            }
            bytes += layouts[global.ty].size.next_multiple_of(16);
        }
        if bytes > WORKGROUP_BYTES {
            refuse(format!("uses {bytes} B of workgroup memory: at most {WORKGROUP_BYTES}"));
        }
    }
    violations
}

/// W-05: the values between the stages and the bind groups. Values count as wgpu counts them: a vertex stage's outputs,
/// and a fragment stage's inputs with those of its built-ins that take a place.
fn stages_fit(checked: &Checked) -> Vec<Violation> {
    let module = &checked.module;
    let bindings = |ty: Handle<naga::Type>, binding: &Option<Binding>| -> Vec<Binding> {
        match (binding, &module.types[ty].inner) {
            (Some(binding), _) => vec![binding.clone()],
            (None, TypeInner::Struct { members, .. }) => {
                members.iter().filter_map(|member| member.binding.clone()).collect()
            }
            _ => Vec::new(),
        }
    };
    let mut violations = Vec::new();
    for entry in &module.entry_points {
        let function = &entry.function;
        let between: Vec<Binding> = match entry.stage {
            ShaderStage::Vertex => {
                function.result.iter().flat_map(|result| bindings(result.ty, &result.binding)).collect()
            }
            ShaderStage::Fragment => {
                function.arguments.iter().flat_map(|input| bindings(input.ty, &input.binding)).collect()
            }
            _ => continue,
        };
        let taken = |binding: &Binding| match binding {
            Binding::Location { .. } => 1,
            Binding::BuiltIn(_) if entry.stage == ShaderStage::Vertex => 0,
            Binding::BuiltIn(BuiltIn::Position { .. }) => 0,
            Binding::BuiltIn(BuiltIn::Barycentric { .. }) => 3,
            Binding::BuiltIn(_) => 1,
        };
        let count: u32 = between.iter().map(taken).sum();
        let past = |binding: &Binding| matches!(binding, Binding::Location { location, .. } if *location >= VARYINGS);
        if count > VARYINGS || between.iter().any(past) {
            violations.push(Violation {
                rule: "W-05",
                name: entry.name.clone(),
                at: checked.declared(&entry.name),
                what: format!(
                    "takes {count} values between the stages: at most {VARYINGS}, at locations below {VARYINGS}"
                ),
            });
        }
    }
    for (handle, global) in module.global_variables.iter() {
        if let Some(binding) = global.binding.as_ref().filter(|binding| binding.group >= GROUPS) {
            violations.push(Violation {
                rule: "W-05",
                name: global.name.clone().unwrap_or_default(),
                at: start(module.global_variables.get_span(handle)),
                what: format!("is in bind group {}: there are {GROUPS}, from 0", binding.group),
            });
        }
    }
    violations
}

/// A program built in half never leaves an `fma` for naga to work out. naga folds an `f16` one through `f32` and rounds
/// twice (`naga_rounds_a_half_fma_twice`), so it can differ by a bit from the one a GPU runs. One with an argument
/// known only at run time stays a call.
///
/// A folded call is gone from the module, and so is what type it had: any `fma` in the text with no call to show for it
/// is refused. Those left whose arguments are all constants would fold when the pipeline is made.
fn no_folded_fma(checked: &Checked) -> Vec<Violation> {
    let module = &checked.module;
    let functions = module.functions.iter().map(|(_, function)| function);
    let functions = functions.chain(module.entry_points.iter().map(|entry| &entry.function));
    let mut run = BTreeSet::new();
    for expressions in functions.map(|function| &function.expressions) {
        for (handle, expression) in expressions.iter() {
            if matches!(expression, Expression::Math { fun: naga::MathFunction::Fma, .. })
                && !made_of(expressions, handle, &constant)
            {
                run.insert(start(expressions.get_span(handle)));
            }
        }
    }
    let source = &checked.source;
    let mut violations = Vec::new();
    for (at, name) in source.match_indices("fma") {
        let in_a_word = source[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_');
        // A call, with a comment before its parenthesis or not. One written out inside a comment is refused too.
        let called = source[at + name.len()..].trim_start().starts_with(['(', '/']);
        if called && !in_a_word && !run.contains(&at) {
            let what =
                "is worked out by naga, which rounds an `f16` one twice: write its value, or `a * b + c`";
            violations.push(Violation { rule: "const", name: name.to_owned(), at, what: what.to_owned() });
        }
    }
    violations
}

/// `source` as a device with half floats and barycentrics takes it.
fn checked(source: &str) -> Checked {
    let capabilities =
        naga::valid::Capabilities::SHADER_FLOAT16 | naga::valid::Capabilities::SHADER_BARYCENTRICS;
    let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|error| panic!("{source}\n{error}"));
    let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), capabilities)
        .validate(&module)
        .unwrap_or_else(|error| panic!("{source}\n{error:?}"));
    Checked { source: source.to_owned(), module, info }
}

mod w_rules {
    use super::*;

    /// What M6 left that breaks a rule, by rule, file and name.
    const LEFT_BY_M6: &str = include_str!("rules_m6.txt");

    type Built = fn(&RenderSettings) -> bool;

    /// The entry points with a storage texture that not every renderer builds, by what builds them. The rest are built
    /// wherever a zone needs them, the phones included.
    const BY_SETTINGS: [(&[&str], Built); 4] = [
        (&crate::temporal::RESOLVE_ENTRIES, |settings| settings.temporal),
        // `OcclusionSetting::Full` would build these on a phone: only the sandbox's `--ao` asks for it.
        (&["cs_gtao_depths", "cs_gtao", "cs_gtao_denoise"], |settings| {
            settings.ambient_occlusion.gtao.is_some()
        }),
        (&["cs_froxel_light", "cs_froxel_integrate"], |settings| settings.froxels && settings.temporal),
        (&["cs_screen_reflections", "cs_screen_reflections_counted"], |settings| {
            crate::screen_reflections::traces(settings.screen_reflections, settings.temporal)
        }),
    ];

    fn on_phones(entry: &str) -> bool {
        let table = TierTable::shipped();
        let built = BY_SETTINGS.iter().find(|(entries, _)| entries.contains(&entry)).map(|(_, built)| built);
        [TierId::MobileHigh, TierId::MobileLow]
            .into_iter()
            .any(|id| built.is_none_or(|built| built(&table.get(id).render_settings())))
    }

    /// A rule, a file and what in it breaks the rule.
    type Key = (&'static str, &'static str, String);

    fn left_by_m6() -> BTreeSet<Key> {
        let mut left = BTreeSet::new();
        for line in LEFT_BY_M6.lines().filter(|line| !line.starts_with('#')) {
            let (rule, names) = line.split_once(' ').expect("`<rule> <file>: <name> ...`");
            let (file, names) = names.split_once(": ").expect("`<rule> <file>: <name> ...`");
            left.extend(names.split(' ').map(|name| (rule, file, name.to_owned())));
        }
        left
    }

    /// What `shipped` breaks that isn't in `left`, and what of `left` it still breaks. A name in `left` covers one
    /// violation of its rule in a program, not a second beside it.
    fn breaks(shipped: &Shipped, left: &BTreeSet<Key>) -> (Vec<String>, BTreeSet<Key>) {
        let checked = &shipped.checked;
        let rules = [
            single_exit(checked),
            no_overrides(checked),
            no_storage_textures(checked, &on_phones),
            workgroups_fit(checked),
            stages_fit(checked),
        ];
        let (mut broken, mut seen) = (Vec::new(), BTreeSet::new());
        for violation in rules.into_iter().flatten() {
            let key = (violation.rule, shipped.place(violation.at).0.file_name(), violation.name.clone());
            if !left.contains(&key) || !seen.insert(key) {
                broken.push(shipped.describe(&violation));
            }
        }
        (broken, seen)
    }

    #[test]
    fn every_shipped_program_keeps_them() {
        let left = left_by_m6();
        let (mut found, mut storing, mut broken) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
        for shipped in shipped() {
            let storage = no_storage_textures(&shipped.checked, &|_| true);
            storing.extend(storage.into_iter().map(|violation| violation.name));
            let (new, still) = breaks(&shipped, &left);
            broken.extend(new);
            found.extend(still);
        }
        for (rule, file, name) in left.difference(&found) {
            broken.insert(format!("{rule} in {file}: `{name}` keeps it now: take it out of rules_m6.txt"));
        }
        for entry in BY_SETTINGS.iter().flat_map(|(entries, _)| entries.iter()) {
            if !storing.contains(*entry) {
                broken.insert(format!(
                    "W-03: no `{entry}` uses a storage texture now: take it out of BY_SETTINGS"
                ));
            }
        }
        let broken: Vec<String> = broken.into_iter().collect();
        assert!(broken.is_empty(), "shaders break M7's rules:\n{}", broken.join("\n"));
    }

    #[test]
    fn a_name_m6_left_covers_one_fault() {
        let edited = |program, file, entry: &str, more: &str| {
            let mut sources = ShaderSources::compiled_in();
            let text = sources.get(file);
            assert_eq!(text.matches(entry).count(), 1);
            let text = text.replace(entry, &format!("{entry}\n{more}"));
            sources.set(file, text);
            breaks(&Shipped::new(program, sources, Precision::Full), &left_by_m6()).0
        };
        let water = "fn fs_water(vertex: WaterVaryings) -> @location(0) vec4<f32> {";
        let water = |more: &str| edited(Program::Water, ShaderFile::Water, water, more);
        assert_eq!(water(""), Vec::<String>::new());
        let second = water("if vertex.bank > 2.0 { return vec4<f32>(); }");
        assert!(second.len() == 1 && second[0].contains("`fs_water` returns early"), "{second:?}");

        let compose = "fn cs_compose(@builtin(global_invocation_id) id: vec3<u32>) {";
        let compose = |more: &str| edited(Program::Ambient, ShaderFile::Probes, compose, more);
        assert_eq!(compose(""), Vec::<String>::new());
        let second = compose("textureStore(relit_atlas, vec3<u32>(), vec4<f32>());");
        assert!(
            second.len() == 1 && second[0].contains("`cs_compose` uses the storage texture"),
            "{second:?}"
        );
    }

    /// Each fragment stage takes `uv` and `front`, may read `held`, a uniform, and ends in one return.
    #[test]
    fn w01_refuses_a_return_only_some_pixels_take() {
        let exits = |helpers: &str, body: &str| {
            let source = format!(
                "struct Held {{ on: f32, many: u32 }}
                @group(0) @binding(0) var<uniform> held: Held;
                @group(0) @binding(1) var picture: texture_2d<f32>;
                override VARIANT: bool = false;
                const NONE = vec4<f32>(0.0);
                {helpers}
                @fragment fn fs(@location(0) uv: vec2<f32>, @builtin(front_facing) front: bool)
                    -> @location(0) vec4<f32> {{ {body} return vec4<f32>(uv, 0.0, 1.0); }}"
            );
            single_exit(&checked(&source)).len()
        };
        assert_eq!(exits("", ""), 0);
        assert_eq!(exits("", "var share = 0.0; if uv.x > 0.0 { share = 1.0; } _ = share;"), 0);
        assert_eq!(exits("", "if held.on > 0.0 { return NONE; }"), 0);
        assert_eq!(exits("", "if VARIANT { return NONE; }"), 0);
        // naga keeps `&&` in a variable of its own.
        assert_eq!(exits("", "if VARIANT && held.on > 0.0 { return NONE; }"), 0);
        assert_eq!(exits("", "var on = false; if held.on > 0.0 { on = true; } if on { return NONE; }"), 0);
        let met = "switch held.many { case 1u: { if uv.x > 0.0 { break; } } default: {} }";
        assert_eq!(exits("", &format!("{met} if held.on > 0.0 {{ return NONE; }}")), 0);
        // A helper's own early return didn't crash.
        let kept = "fn kept(x: f32) -> bool { if x > 0.5 { return true; } return false; }";
        assert_eq!(exits(kept, "var share = 0.0; if kept(uv.x) { share = 1.0; } _ = share;"), 0);
        // `discard` is another rule's (docs/conventions.md).
        assert_eq!(exits("", "if uv.x > 0.0 { discard; }"), 0);

        // `fs_beam`'s, which crashed, then what `fs_shaft_march` had.
        assert_eq!(exits("", "let near = held.on > 0.0; if front == near { return NONE; }"), 1);
        assert_eq!(exits("", "let near = saturate(1.0 - length(uv)); if near <= 0.0 { return NONE; }"), 1);
        assert_eq!(exits("", "if uv.x > 0.0 { return NONE; } else { return vec4<f32>(1.0); }"), 2);
        assert_eq!(exits("", "if uv.x > 0.0 { if held.on > 0.0 { { return NONE; } } }"), 1);
        assert_eq!(exits("", "if held.on > 0.0 { if uv.x > 0.0 { return NONE; } }"), 1);
        assert_eq!(exits("", "switch u32(uv.x) { case 1u: { return NONE; } default: {} }"), 1);
        assert_eq!(
            exits("", "for (var i = 0u; i < held.many; i++) { if held.on > 0.0 { return NONE; } }"),
            1
        );
        // Those that `break` leave the rest, which are some pixels only.
        let after = "case 1u: { if uv.x > 0.0 { break; } return NONE; } default: {}";
        assert_eq!(exits("", &format!("switch held.many {{ {after} }}")), 1);
        assert_eq!(exits("", &format!("switch 1u {{ {after} }}")), 1);
        let flag = "case 1u: { { if uv.x > 0.0 { break; } } on = true; } default: {}";
        assert_eq!(
            exits("", &format!("var on = false; switch held.many {{ {flag} }} if on {{ return NONE; }}")),
            1
        );
        assert_eq!(exits("", "if held.on > 0.0 && uv.x > 0.0 { return NONE; }"), 1);
        assert_eq!(exits("", "var x = 0.0; x = uv.x; if x > 0.0 { return NONE; }"), 1);
        assert_eq!(exits("", "var on = false; if uv.x > 0.0 { on = true; } if on { return NONE; }"), 1);
        assert_eq!(exits("", "var on = vec2<bool>(); on[u32(uv.x)] = true; if on.x { return NONE; }"), 1);
        let write = "fn write(on: ptr<function, bool>, x: f32) { *on = x > 0.0; }";
        assert_eq!(exits(write, "var on = false; write(&on, uv.x); if on { return NONE; }"), 1);
        assert_eq!(exits("", "if textureLoad(picture, vec2<u32>(), 0).x > 0.0 { return NONE; }"), 1);
        assert_eq!(exits(kept, "if kept(uv.x) { return NONE; }"), 1);
    }

    #[test]
    fn w02_refuses_an_override() {
        let new = |source: &str| {
            let source = format!("{source}\n@compute @workgroup_size(1) fn cs() {{}}");
            no_overrides(&checked(&source)).len()
        };
        assert_eq!(new("const NEW: u32 = 4u;"), 0);
        assert_eq!(new("override NEW: bool = false;"), 1);
        assert_eq!(new("override NEW: bool = false; @id(7) override NEWER: bool;"), 2);
        // The kit's case (`wgsl_gate_cases.txt`): the comment ends at a paragraph separator.
        assert_eq!(new("// a \u{2029}override NEW: u32 = 4u;"), 1);
        // A violation names the file and line it was written at, so a listed name in another file is a new one.
        let sources = {
            let mut sources = ShaderSources::compiled_in();
            sources.set(
                ShaderFile::Ui,
                format!("{}\noverride FADE_SAMPLES: u32 = 1u;", sources.get(ShaderFile::Ui)),
            );
            sources
        };
        let edited = Shipped::new(Program::Ui, sources, Precision::Full);
        let line = edited.checked.source.matches('\n').count() as u32 + 1;
        let found = no_overrides(&edited.checked);
        let described = edited.describe(&found[0]);
        assert!(described.starts_with(&format!("W-02 in ui, ui.wgsl:{line}: `FADE_SAMPLES`")), "{described}");
    }

    #[test]
    fn w03_refuses_a_storage_texture_the_phones_build() {
        let source = "alias Written = texture_storage_2d<rgba16float, write>;
            @group(0) @binding(0) var drawn: Written;
            @group(0) @binding(1) var picture: texture_2d<f32>;
            fn keep(color: vec4<f32>) { textureStore(drawn, vec2<u32>(), color); }
            fn on(color: vec4<f32>) { keep(color); }
            @compute @workgroup_size(1) fn cs_reads() { _ = textureLoad(picture, vec2<u32>(), 0); }
            @compute @workgroup_size(1) fn cs_writes() { on(vec4<f32>()); }";
        let refused = |built: &str| no_storage_textures(&checked(source), &|entry| entry == built).len();
        assert_eq!(refused("cs_reads"), 0);
        assert_eq!(refused("cs_writes"), 1);
        // One no setting is known to build is the phones' too.
        assert!(on_phones("cs_new") && !on_phones("cs_gtao"));
        // And the desktops build all of those their settings are known to.
        let table = TierTable::shipped();
        let desktop = table.get(TierId::DesktopHigh).render_settings();
        assert!(BY_SETTINGS.iter().all(|(_, built)| built(&desktop)));
    }

    #[test]
    fn w04_refuses_a_workgroup_past_the_floor() {
        let refused = |source: &str| workgroups_fit(&checked(source)).len();
        assert_eq!(refused("@compute @workgroup_size(128) fn cs() {}"), 0);
        assert_eq!(refused("@compute @workgroup_size(8, 8, 2) fn cs() {}"), 0);
        assert_eq!(refused("@compute @workgroup_size(16, 9) fn cs() {}"), 1);
        assert_eq!(refused("@compute @workgroup_size(1, 1, 65) fn cs() {}"), 1);
        assert_eq!(refused("const N = 64; @compute @workgroup_size(N * 2, 2) fn cs() {}"), 1);
        assert_eq!(refused("override N: u32 = 8u; @compute @workgroup_size(N) fn cs() {}"), 1);
        let memory = |globals: &str, body: &str| {
            refused(&format!("{globals} @compute @workgroup_size(1) fn cs() {{ {body} }}"))
        };
        assert_eq!(memory("var<workgroup> a: array<u32, 4088>;", "a[0] = 1u;"), 0);
        assert_eq!(memory("var<workgroup> a: array<u32, 4089>;", "a[0] = 1u;"), 1);
        assert_eq!(memory("var<workgroup> a: array<u32, 4089>;", ""), 0);
        // 16,344 B as written, 16,368 as WebGPU rounds each variable up.
        let two = "var<workgroup> a: array<u32, 4085>; var<workgroup> b: u32;";
        assert_eq!(memory(two, "a[0] = 1u; b = 1u;"), 1);
        assert_eq!(memory(&format!("{two} fn on() {{ b = 1u; }}"), "a[0] = 1u; on();"), 1);
        assert_eq!(
            memory(
                "struct S { v: vec3<f32>, f: vec3<f32> } var<workgroup> a: array<S, 512>;",
                "a[0].v.x = 1.0;"
            ),
            1
        );
        assert_eq!(memory("override N: u32 = 9u; var<workgroup> a: array<u32, N>;", "a[0] = 1u;"), 1);
    }

    #[test]
    fn w05_refuses_more_than_the_stages_pass_on() {
        let refused = |source: &str| stages_fit(&checked(source)).len();
        let members = |count: u32| -> String {
            (0..count).map(|at| format!("@location({at}) m{at}: vec4<f32>, ")).collect()
        };
        let vertex = |count: u32| {
            refused(&format!(
                "struct Out {{ @builtin(position) at: vec4<f32>, {} }}
                @vertex fn vs() -> Out {{ var out: Out; return out; }}",
                members(count)
            ))
        };
        assert_eq!((vertex(15), vertex(16)), (0, 1));
        let fragment = |count: u32, input: &str| {
            refused(&format!(
                "struct In {{ @builtin(position) at: vec4<f32>, {} }} @fragment fn fs(in: In, {input}) {{}}",
                members(count)
            ))
        };
        assert_eq!((fragment(15, ""), fragment(16, "")), (0, 1));
        // A built-in takes a place too, and a location its number.
        let front = "@builtin(front_facing) front: bool";
        assert_eq!((fragment(14, front), fragment(15, front)), (0, 1));
        let barycentric = "@builtin(barycentric) corner: vec3<f32>";
        assert_eq!((fragment(12, barycentric), fragment(13, barycentric)), (0, 1));
        assert_eq!(refused("@fragment fn fs(@location(15) uv: vec2<f32>) {}"), 1);
        let group = |group: u32| {
            refused(&format!(
                "@group({group}) @binding(0) var<uniform> held: vec4<f32>;
                fn on() -> f32 {{ return held.x; }}
                @compute @workgroup_size(1) fn cs() {{ _ = on(); }}"
            ))
        };
        assert_eq!((group(3), group(4)), (0, 1));
    }

    /// W-06, `f16` only in a program built in half, is [`validate_at`]'s: naga is given `f16` for no other. The CPU
    /// builds one only on a device with `shader_f16` ([`module_at`]).
    #[test]
    fn w06_only_a_program_built_in_half_takes_f16() {
        let ui = |text: &str| {
            let mut sources = ShaderSources::compiled_in();
            sources.set(ShaderFile::Ui, format!("{text}\n{}", sources.get(ShaderFile::Ui)));
            [Precision::Full, Precision::Half].map(|at| validate_at(Program::Ui, &sources, at).is_ok())
        };
        assert_eq!(ui("alias h16 = f32; fn on(x: h16) -> h16 { return x; }"), [true, true]);
        assert_eq!(ui("enable f16; alias h16 = f16; fn on(x: h16) -> h16 { return x; }"), [false, true]);
        assert_eq!(ui("enable f16; fn on(x: f32) -> f32 { return f32(f16(x)); }"), [false, true]);
        // Nothing uses it, and a device without it refuses the module all the same.
        assert_eq!(ui("enable f16;"), [false, true]);
    }
}

mod const_rules {
    use super::*;

    #[test]
    fn no_program_built_in_half_folds_an_fma() {
        let broken: BTreeSet<String> = shipped()
            .filter(|shipped| shipped.precision == Precision::Half)
            .flat_map(|shipped| {
                let found = no_folded_fma(&shipped.checked);
                found.iter().map(|violation| shipped.describe(violation)).collect::<Vec<_>>()
            })
            .collect();
        let broken: Vec<String> = broken.into_iter().collect();
        assert!(broken.is_empty(), "shaders leave an `fma` to naga:\n{}", broken.join("\n"));
    }

    /// Why the rule is there. 683/512 × 3/4 is 1 + 2⁻¹¹, halfway between two `f16`s, and 2⁻²⁴ more puts the sum past
    /// halfway, so it rounds up. `f32` can't hold that last bit: naga's sum rounds to halfway first, then down to 1.
    /// If this fails, naga has mended it, and the rule can go.
    #[test]
    fn naga_rounds_a_half_fma_twice() {
        let (a, b, c) = (683.0 / 512.0, 0.75, 1.0 / f64::from(1 << 24));
        let source = format!(
            "enable f16;
            fn folded() -> f16 {{ return fma({a:?}h, {b:?}h, {c:?}h); }}
            fn apart() -> f16 {{ return {a:?}h * {b:?}h; }}"
        );
        let module = checked(&source).module;
        let value = |name: &str| {
            let (_, function) =
                module.functions.iter().find(|(_, function)| function.name.as_deref() == Some(name)).unwrap();
            let mut literals = function.expressions.iter().filter_map(|(_, expression)| match *expression {
                Expression::Literal(naga::Literal::F16(value)) => Some(value.to_f64()),
                _ => None,
            });
            literals.next_back().expect("folded")
        };
        // `f64` holds the sum exactly, and past halfway it rounds up. `half`'s own `from_f64` can't say so: on x86-64 it
        // rounds twice too.
        assert!(a * b + c > 1.0 + 1.0 / 2048.0);
        assert_eq!(value("folded"), 1.0);
        assert_eq!(value("apart"), 1.0);
    }

    #[test]
    fn it_refuses_an_fma_known_before_run_time() {
        let refused = |body: &str| {
            let source = format!(
                "enable f16;
                alias h16 = f16;
                const K: h16 = 0.75;
                override O: h16 = 0.75;
                @group(0) @binding(0) var<uniform> held: vec4<h16>;
                fn on(x: h16) -> h16 {{ {body} }}
                @fragment fn fs() -> @location(0) vec4<f32> {{ return vec4<f32>(f32(on(held.x))); }}"
            );
            no_folded_fma(&checked(&source)).len()
        };
        assert_eq!(refused("return x * K + K;"), 0);
        assert_eq!(refused("return fma(x, K, K);"), 0);
        assert_eq!(refused("return fma(vec3<h16>(K), held.xyz, vec3<h16>(K)).y;"), 0);
        assert_eq!(refused("var k = K; return fma(k, K, K);"), 0);
        assert_eq!(refused("return pfma(x); } fn pfma(x: h16) -> h16 { return x;"), 0);

        assert_eq!(refused("return fma(1.5h, 0.75h, 2.0h);"), 1);
        assert_eq!(refused("return x * fma(K, K, K);"), 1);
        // Folded into a larger value, which starts elsewhere.
        assert_eq!(refused("return x * (1.0h + fma(K, K, K));"), 1);
        assert_eq!(refused("return fma(vec3<h16>(K), vec3<h16>(K), vec3<h16>()).y;"), 1);
        assert_eq!(refused("const k = fma /* a */ (K, K, K); return x * k;"), 1);
        assert_eq!(
            refused("if x > K { return on_none(); } return x; } fn on_none() -> h16 { return fma(K, K, K);"),
            1
        );
        // naga keeps these two calls, and works them out as it makes the pipeline.
        assert_eq!(refused("let k = K; return x * fma(k, k, k);"), 1);
        assert_eq!(refused("return x * fma(O, K, K);"), 1);
    }
}
