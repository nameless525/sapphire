//! Run checked M6 hooks on the original VM, observing raw frame values before command drain.
use sapphire_gameplay::{HookFrame, ScriptCommand};
use sapphire_script::{HookEnd, Limits, ScriptVm, compile, cook, scan::scan};

fn fire(body: &str) -> ([u64; 2], Vec<u64>) {
    let vm = ScriptVm::new(Limits::default()).unwrap();
    let code = cook(&format!("return {{ hook = function() {body} end }}")).unwrap();
    let hooks = vm.load(&code, "=test").unwrap();
    let hook = hooks.hook("hook").unwrap().unwrap();
    let mut frame = HookFrame::new(0);
    assert_eq!(frame.board[0].to_bits(), 0);
    assert_eq!(vm.fire(&mut frame, &hook, ()), HookEnd::Returned);
    assert!(!frame.fault);
    assert_eq!(frame.board[0].to_bits(), 0);
    let marks = frame
        .queued()
        .iter()
        .map(|cmd| match cmd {
            ScriptCommand::Mark(v) => v.to_bits(),
            _ => panic!("unexpected command"),
        })
        .collect();
    ([frame.board[0].to_bits(), frame.board[1].to_bits()], marks)
}

fn signed_zero() {
    let ([input, direct], marks) =
        fire("sapphire.set_board(1, math.atan2(-sapphire.board(0), -1) < 0 and 1 or 2)");
    assert!(marks.is_empty());
    assert_eq!(direct, 1.0_f64.to_bits());
    println!("direct board0={input:016x} board1={direct:016x}");
    for (name, normalize, sign, expected) in [
        ("preserved", "", 1_u64 << 63, 1.0_f64),
        ("normalized", "if y == 0 then y = 0 end", 0, 2.0_f64),
    ] {
        let ([_, board], marks) = fire(&format!(
            "
            local y = -sapphire.board(0)
            {normalize}
            sapphire.mark(y)
            local angle = math.atan2(y, -1)
            sapphire.mark(angle)
            sapphire.set_board(1, angle < 0 and 1 or 2)
        "
        ));
        let [y, angle]: [u64; 2] = marks.try_into().unwrap();
        println!("{name} y={y:016x} angle={angle:016x} board1={board:016x}");
        assert_eq!(y, sign);
        assert_eq!(angle, sign | f64::from(std::f32::consts::PI).to_bits());
        assert_eq!(board, expected.to_bits());
    }
}

fn modulo() {
    // Same first differing pair as sapphire_script/tests/determinism.rs. Force a rounded
    // product for the split control. Only the fused control uses mul_add.
    let (i, a, b, split, fused) = (1..100_000)
        .find_map(|i| {
            let (a, b) = (f64::from(i) * 0.37, 1.1 + f64::from(i) * 0.001);
            let q = (a / b).floor();
            let split = (a - std::hint::black_box(q * b)).to_bits();
            let fused = (-q).mul_add(b, a).to_bits();
            (split != fused).then_some((i, a, b, split, fused))
        })
        .unwrap();
    let args = format!("local a, b = sapphire.board(0) + {a:?}, sapphire.board(0) + {b:?}");
    let (_, marks) = fire(&format!("{args} sapphire.mark(a % b)"));
    let [vm]: [u64; 1] = marks.try_into().unwrap();
    let (_, observed) = fire(&format!(
        "{args} sapphire.mark(a) sapphire.mark(b) sapphire.mark(a % b)"
    ));
    assert_eq!(observed, [a.to_bits(), b.to_bits(), vm]);
    let literal = format!("return {{ x = {a:?} % {b:?} }}");
    let refusal = cook(&literal).unwrap_err();
    let bytes = compile::compile_unchecked(&literal, 1).unwrap();
    let [fold]: [u64; 1] = scan(&bytes).unwrap().numbers.try_into().unwrap();
    println!(
        "pair i={i} a={a:?}/{:016x} b={b:?}/{:016x}",
        observed[0], observed[1]
    );
    println!("mod split={split:016x} fused={fused:016x} vm={vm:016x} fold={fold:016x}");
    println!("literal {refusal:?}");
    assert_eq!(i, 10);
    assert_eq!((split, fused), (0x3fd7ae147ae147b0, 0x3fd7ae147ae147ac));
    assert_eq!((vm, fold), (split, split));
}

fn main() {
    signed_zero();
    modulo();
}
