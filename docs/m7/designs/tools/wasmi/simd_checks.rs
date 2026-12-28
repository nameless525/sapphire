use wasmi::{Config, Engine, Linker, Module, Store, V128};
use wasmi_core::simd::{
    f32x4_relaxed_madd, f32x4_relaxed_nmadd, f64x2_relaxed_madd, f64x2_relaxed_nmadd,
};

// A single exported function f(a: v128, b: v128, c: v128) -> v128.
fn module(op: u8) -> Vec<u8> {
    let mut m = b"\0asm\x01\0\0\0".to_vec();
    m.extend([1, 8, 1, 0x60, 3, 0x7b, 0x7b, 0x7b, 1, 0x7b]);
    m.extend([3, 2, 1, 0, 7, 5, 1, 1, b'f', 0, 0]);
    let mut code = vec![0, 0x20, 0, 0x20, 1];
    match op {
        0xe6 | 0xf2 => code.extend([0xfd, op, 1, 0x20, 2, 0xfd, op - 2, 1]),
        0x85..=0x88 => code.extend([0x20, 2, 0xfd, op, 2]),
        _ => unreachable!(),
    }
    code.push(0x0b);
    m.extend([10, code.len() as u8 + 2, 1, code.len() as u8]);
    m.extend(code);
    m
}

fn main() {
    let patched = std::env::args().nth(1).as_deref() == Some("--patched");
    let mut cfg = Config::default();
    cfg.wasm_simd(true).wasm_relaxed_simd(false);
    let engine = Engine::new(&cfg);
    for op in 0x85..=0x88 {
        let err = Module::new(&engine, &module(op)[..])
            .err()
            .expect("relaxed opcode must fail");
        assert!(err.to_string().contains("relaxed SIMD"), "{err}");
        println!("0x1{:02x}: {err}", op & 127);
    }
    macro_rules! check {
        ($ty:ty, $nan:expr, $mul:expr, $madd:ident, $nmadd:ident) => {{
            let m = Module::new(&engine, &module($mul)[..]).unwrap();
            let mut store = Store::new(&engine, ());
            let inst = Linker::new(&engine)
                .instantiate_and_start(&mut store, &m)
                .unwrap();
            let f = inst
                .get_typed_func::<(V128, V128, V128), V128>(&store, "f")
                .unwrap();
            let v = |n: $ty| {
                V128::from(
                    (n.to_bits() as u128) * (u128::MAX / ((1u128 << (8 * size_of::<$ty>())) - 1)),
                )
            };
            let eps = <$ty>::EPSILON;
            let nan = <$ty>::from_bits($nan);
            for (a, b, c, want) in [
                (1.0 + eps, 1.0 - eps, -1.0, 0.0),
                (<$ty>::from_bits($nan | 123), 1.0, 0.0, nan),
                (0.0, <$ty>::INFINITY, 1.0, nan),
                (<$ty>::INFINITY, 1.0, <$ty>::NEG_INFINITY, nan),
                (-0.0, 1.0, -0.0, -0.0),
                (2.0, -3.0, 4.0, -2.0),
            ] {
                let args = (v(a), v(b), v(c));
                assert_eq!(f.call(&mut store, args).unwrap(), v(want));
                if patched {
                    assert_eq!($madd(v(a), v(b), v(c)), v(want));
                    assert_eq!($nmadd(v(-a), v(b), v(c)), v(want));
                }
            }
        }};
    }
    check!(
        f32,
        0x7fc00000,
        0xe6,
        f32x4_relaxed_madd,
        f32x4_relaxed_nmadd
    );
    check!(
        f64,
        0x7ff8000000000000,
        0xf2,
        f64x2_relaxed_madd,
        f64x2_relaxed_nmadd
    );
    println!("12 regular SIMD checks passed, patched helper checks = {patched}");
}
