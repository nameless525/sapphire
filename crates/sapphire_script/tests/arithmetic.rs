//! Luau's arithmetic over many awkward values (M7 ED12): `%`, `//`, the rounding and square root builtins, and
//! vectors, which are 32-bit and C++'s own. The attack in `determinism.rs` runs each a few times in a fight. This
//! runs each on every pair of what floors, signs of zero and subnormals get wrong, and holds what they answer to
//! Rust's where Rust has the same operation, and to one digest on every machine for all of it.
//!
//! MSVC is why: Luau turns `/fp:fast` on round some of these for it alone, which our `mlua-sys` takes out
//! (`third_party/mlua-sys/build/msvc/sapphire_luau_math.h`).

use std::cell::RefCell;
use std::ffi::c_int;

use mlua::{ffi, lua_State};
use sapphire_gameplay::{HookFrame, StateHasher};
use sapphire_script::bindings::in_host;
use sapphire_script::{Binding, HookEnd, Limits, ScriptVm, cook};

thread_local! {
    static SEEN: RefCell<Vec<f64>> = const { RefCell::new(Vec::new()) };
}

/// `sapphire.see(...)`: keeps each number it's given, up to anything that isn't one.
unsafe extern "C-unwind" fn see(state: *mut lua_State) -> c_int {
    let number = |index| {
        // SAFETY: Luau passes a live state, `index` is one of its arguments, and neither call raises.
        unsafe {
            (ffi::lua_type(state, index) == ffi::LUA_TNUMBER)
                .then(|| ffi::lua_tonumberx(state, index, std::ptr::null_mut()))
        }
    };
    // SAFETY: the same live state.
    let count = unsafe { ffi::lua_gettop(state) };
    in_host(|| SEEN.with_borrow_mut(|seen| seen.extend((1..=count).map_while(number))));
    0
}

/// Each hook takes two numbers and shows what it makes of them. A builtin is called by name, which runs the
/// interpreter's fast one, and through a local that could hold any function, which runs the library's.
const SOURCE: &str = r#"
local function through(f, ...) return f(...) end
local OPS = {math.floor, math.ceil, math.round, math.sqrt, math.abs, math.sign}

return {
    numbers = function(a, b)
        sapphire.see(a % b, a // b, math.floor(a), math.ceil(a), math.round(a), math.sqrt(a))
        for i = 1, #OPS do
            sapphire.see(through(OPS[i], a))
        end
    end,
    constants = function(a, b)
        sapphire.see(a % 0.77, a % 1, a % -3, a // 0.3, a // -7, 1 / a, 1 - a, a / 3, a * 0.1 + b)
    end,
    mixes = function(a, b)
        sapphire.see(a * b + a, a * b - b, b - a * b, a + b, a - b, a * b, a / b, -a)
        sapphire.see(math.min(a, b), math.max(a, b), math.clamp(a, -1.5, 2.5), math.lerp(a, b, 0.3), math.lerp(a, b, 1))
        sapphire.see(math.deg(a), math.rad(a), a ^ 2, a ^ 3, a ^ 0.5)
    end,
    vectors = function(a, b)
        local v, w = vector.create(a, b, 0.7), vector.create(b, 1.1, a)
        local function each(r) sapphire.see(r.x, r.y, r.z) end
        each(v + w) each(v - w) each(v * w) each(v / w) each(v // w)
        each(v * b) each(v / b) each(v // b) each(a // w) each(v // 0.3) each(-v)
        each(vector.floor(v)) each(vector.ceil(v)) each(vector.abs(v)) each(vector.sign(v))
        each(vector.min(v, w)) each(vector.max(v, w)) each(vector.lerp(v, w, 0.3))
        each(vector.clamp(v, vector.create(-1.5, -1.5, -1.5), vector.create(2.5, 2.5, 2.5)))
        each(vector.cross(v, w)) each(vector.normalize(v))
        sapphire.see(vector.dot(v, w), vector.magnitude(v))
    end,
}
"#;

/// Both signs of: zero, subnormals, a half and its neighbours, whole numbers and just beside them, halves that round
/// to even or don't, where doubles run out of halves and then of odd numbers, and the largest there are.
fn awkward() -> Vec<f64> {
    let mut values = vec![
        0.0,
        f64::from_bits(1),
        f64::MIN_POSITIVE.next_down(),
        f64::MIN_POSITIVE,
        f64::from(f32::from_bits(1)),
        f64::from(f32::MIN_POSITIVE),
        1e-9,
        0.1,
        0.3,
        0.7,
        1.0 / 3.0,
        0.5_f64.next_down(),
        0.5,
        0.5_f64.next_up(),
        1.0_f64.next_down(),
        1.0,
        1.0_f64.next_up(),
        1.1,
        1.5,
        2.5,
        3.0_f64.next_down(),
        3.0,
        7.0,
        7.3,
        360.0,
        1234.567,
        2_147_483_647.5,
        4_503_599_627_370_495.5,
        9_007_199_254_740_991.0,
        9_007_199_254_740_994.0,
        1e17,
        1e38,
        1e39,
        1e300,
        f64::MAX,
        f64::INFINITY,
    ];
    values.extend(values.clone().iter().map(|value| -value));
    values.push(f64::NAN);
    values
}

/// Pairs a script would have: up to a few thousand either way, from a fixed generator.
fn ordinary() -> impl Iterator<Item = (f64, f64)> {
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 11) as f64 / (1_u64 << 53) as f64
    };
    (0..4000).map(move |_| ((next() - 0.5) * 8000.0, (next() - 0.5) * 20.0))
}

/// A NaN's own bits differ between processors, and a script can't read them.
fn bits(value: f64) -> u64 {
    if value.is_nan() { f64::NAN.to_bits() } else { value.to_bits() }
}

struct Vm {
    vm: ScriptVm,
    hooks: sapphire_script::HookTable,
}

impl Vm {
    fn new() -> Self {
        // SAFETY: `see` takes only checked numbers from the live state it's given, leaves its stack alone, returns
        // nothing, raises nothing, runs no bytecode and enters the host. With no arguments, as at startup, it keeps
        // nothing.
        let binding = unsafe { Binding::new("see", see) };
        let vm = ScriptVm::with_bindings(Limits::default(), &[binding]).expect("the VM starts");
        let hooks = vm.load(&cook(SOURCE).expect("cooks"), "=arithmetic").expect("loads");
        Self { vm, hooks }
    }

    /// What `hook` shows for `a` and `b`.
    fn show(&self, hook: &str, a: f64, b: f64) -> Vec<f64> {
        let hook = self.hooks.hook(hook).unwrap().expect("it's in the table");
        SEEN.with_borrow_mut(Vec::clear);
        assert_eq!(self.vm.fire(&mut HookFrame::new(0), &hook, (a, b)), HookEnd::Returned, "{a:?}, {b:?}");
        self.vm.gc_step().expect("collects");
        SEEN.take()
    }
}

fn pairs() -> impl Iterator<Item = (f64, f64)> {
    let values = awkward();
    let all: Vec<_> = values.iter().flat_map(|&a| values.iter().map(move |&b| (a, b))).collect();
    all.into_iter().chain(ordinary())
}

/// Rust's floor, ceiling, rounding and square root are exact or correctly rounded on every machine, and it never
/// fuses a product with a sum, so these are the answers and not only what the machines agree on.
#[test]
fn a_remainder_a_floor_and_the_roundings_are_the_exact_ones() {
    let vm = Vm::new();
    let sign = |a: f64| f64::from(i8::from(a > 0.0) - i8::from(a < 0.0));
    let modulo = |a: f64, b: f64| a - (a / b).floor() * b;
    let held = |hook: &str, (a, b): (f64, f64), expected: &[f64]| {
        let shown = vm.show(hook, a, b);
        assert_eq!(
            shown.iter().copied().map(bits).collect::<Vec<_>>(),
            expected.iter().copied().map(bits).collect::<Vec<_>>(),
            "{hook}({a:?}, {b:?}): {shown:?}, and not {expected:?}"
        );
    };
    for (a, b) in pairs() {
        let rounded = [a.floor(), a.ceil(), a.round(), a.sqrt()];
        let mut numbers = vec![modulo(a, b), (a / b).floor()];
        numbers.extend(rounded);
        numbers.extend(rounded);
        numbers.extend([a.abs(), sign(a)]);
        held("numbers", (a, b), &numbers);
        held(
            "constants",
            (a, b),
            &[
                modulo(a, 0.77),
                modulo(a, 1.0),
                modulo(a, -3.0),
                (a / 0.3).floor(),
                (a / -7.0).floor(),
                1.0 / a,
                1.0 - a,
                a / 3.0,
                a * 0.1 + b,
            ],
        );
    }
}

/// A Luau upgrade that rounds something otherwise moves it, and so does a change to what's run. A machine never may.
const DIGEST: u64 = 0x09dc_a8c4_ba3e_8fd8;

#[test]
fn every_machine_gives_one_digest() {
    let vm = Vm::new();
    let mut hash = StateHasher::new();
    let mut count = 0;
    for (a, b) in pairs() {
        for hook in ["numbers", "constants", "mixes", "vectors"] {
            for value in vm.show(hook, a, b) {
                hash.u64(bits(value));
                count += 1;
            }
        }
    }
    let digest = hash.finish();
    assert_eq!(digest, DIGEST, "this machine's arithmetic differs over {count} numbers: {digest:#018x}");
}

/// The header that takes Luau's `/fp:fast` out leaves this in what it was forced into: without it, this doesn't link.
/// What it does to Luau's own files is `xtask`'s `msvc_reads_luau_without_fast_maths`.
#[cfg(target_env = "msvc")]
#[test]
fn luau_was_built_with_our_header() {
    assert_eq!(ffi::sapphire_luau_math_is_precise, 1);
}
