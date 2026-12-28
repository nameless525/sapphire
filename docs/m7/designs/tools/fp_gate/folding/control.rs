use naga::front::wgsl::parse_str;
use naga::valid::{Capabilities, ValidationFlags, Validator};
use naga::{Expression, Literal, MathFunction};

// Round nonnegative integer units to the nearest multiple of step, ties to even.
fn rn(x: u32, step: u32) -> u32 {
    let (q, r) = (x / step, x % step);
    (q + u32::from(2 * r > step || (2 * r == step && q % 2 == 1))) * step
}

fn main() {
    let source = include_str!("control.wgsl");
    let module = parse_str(source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
    Validator::new(ValidationFlags::all(), Capabilities::SHADER_FLOAT16)
        .validate(&module)
        .unwrap();

    // All quantities here lie in [1, 2), in units of 2^-24.
    let product = 1536 * 1025 * 16;
    let half_bits = |x| 0x3c00 + ((rn(x, 1 << 14) - (1 << 24)) >> 14);
    let direct = half_bits(product - 1);
    let widened = half_bits(rn(product - 1, 2));
    let separate = half_bits(rn(product, 1 << 14) - 1);
    assert_eq!((direct, widened, separate), (0x3e01, 0x3e02, 0x3e02));
    println!("integer reference: direct {direct:04x}, widened {widened:04x}, split {separate:04x}");

    let check = |name: &str, width: u32, expected: u32| {
        let (_, c) = module
            .constants
            .iter()
            .find(|(_, c)| c.name.as_deref() == Some(name))
            .unwrap();
        let actual = match module.global_expressions[c.init] {
            Expression::Literal(Literal::F16(v)) => (16, u32::from(v.to_bits())),
            Expression::Literal(Literal::F32(v)) => (32, v.to_bits()),
            ref other => panic!("{name}: expected a folded scalar, found {other:?}"),
        };
        assert_eq!(actual, (width, expected), "{name}");
        println!(
            "{name:16} f{width} 0x{expected:0digits$x}",
            digits = width as usize / 4
        );
    };
    check("x", 16, 0x3e00);
    check("y", 16, 0x3c01);
    check("z", 16, 0x8001);
    check("halfway", 16, widened);
    check("separate", 16, separate);
    check("half_fma", 16, 0x8010);
    check("half_split", 16, 0);
    check("single_fma", 32, 0xa8800000);
    check("single_split", 32, 0);
    check("abstract_fma", 32, 0x8b800000);
    check("abstract_split", 32, 0);

    let (_, f) = module
        .functions
        .iter()
        .find(|(_, f)| f.name.as_deref() == Some("deferred"))
        .unwrap();
    assert!(f.expressions.iter().any(|(_, e)| matches!(
        e,
        Expression::Math {
            fun: MathFunction::Fma,
            ..
        }
    )));
    let error = parse_str("const bad = fma(1.0lf, 1.0lf, 1.0lf);").unwrap_err();
    assert_eq!(error.message(), "Cannot apply math function to type");
    println!("runtime Fma retained, concrete f64 constant call rejected");
}
