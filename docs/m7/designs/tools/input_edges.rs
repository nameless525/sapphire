//! Synthetic M6 baseline for mapping, touch attribution and deferred combat inputs.
//! No platform loop or hardware. Each row asserts the observed M6 behavior, including
//! stale activations that the M7 design aims to prevent.
//! Run from the research root on macOS with M6 set to a clean checkout and Cargo
//! dependencies cached. INPUT_TARGET_DIR can name an absolute scratch build directory
//! outside the checkout. Otherwise this creates a fresh one.
//!
//!     set -eu
//!     src="$PWD/designs/tools/input_edges.rs"
//!     cd "$M6"
//!     test "$(git --no-replace-objects rev-parse HEAD)" = a73ae4fcc6ec799488fe037bdacd6dceb476742e
//!     status_text="$(git --no-optional-locks status --porcelain --untracked-files=all)"
//!     test -z "$status_text"
//!     d="${INPUT_TARGET_DIR:-$(mktemp -d)}"
//!     CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 cargo +1.99.0 build --frozen --target-dir "$d" -j 4 \
//!       -p sapphire_input -p sapphire_controls -p sapphire_gameplay -p sapphire_platform
//!     MACOSX_DEPLOYMENT_TARGET=14.0 rustc +1.99.0 --edition 2024 "$src" -L "dependency=$d/debug/deps" \
//!       -L "native=$(clang -print-resource-dir)/lib/darwin" \
//!       --extern "sapphire_controls=$d/debug/libsapphire_controls.rlib" \
//!       --extern "sapphire_gameplay=$d/debug/libsapphire_gameplay.rlib" \
//!       --extern "sapphire_platform=$d/debug/libsapphire_platform.rlib" \
//!       --extern "sapphire_input=$d/debug/libsapphire_input.rlib" -o "$d/input_edges"
//!     "$d/input_edges"
#![forbid(unsafe_code)]
use sapphire_controls::CombatControls;
use sapphire_gameplay::{ActorId, Buttons, Stick, replay::ActionSource};
use sapphire_input::{
    ActionEventKind, DeviceKind, InputMap, InputSystem, Key, RawInput, Source, Timestamp,
};
use sapphire_platform::TouchPhase;

fn ms(t: u64) -> Timestamp {
    Timestamp::from_nanos(t * 1_000_000)
}

fn rig(same_context: bool, consume: bool) -> InputSystem {
    let boundary = if same_context {
        ""
    } else {
        "]), (name: \"Menu\", bindings: ["
    };
    let map = InputMap::from_ron(&format!(r#"
        (type: "sapphire::input::InputBindings", version: 1, data: (
            actions: [(name: "dodge", kind: Button), (name: "rally_here", kind: Button, consume: {consume})],
            contexts: [(name: "Combat", bindings: [
                (action: "dodge", source: Key(LeftShift), trigger: DownFromPress, name: "dodge.keyboard"),
                {boundary}
                (action: "rally_here", source: Key(J), trigger: Pressed, name: "rally.keyboard"),
            ])]
        ))
    "#)).unwrap();
    let mut input = InputSystem::new(map);
    for (name, priority) in [("Combat", 0), ("Menu", 5)] {
        if let Some(id) = input.map().context(name) {
            input.enable_context(id, priority);
        }
    }
    input.update(ms(0));
    input
}

fn tap(input: &mut InputSystem, start: u64, key: Key) {
    for (time, down) in [(start, true), (start + 1, false)] {
        input.push(
            ms(time),
            RawInput::Key {
                scancode: key.scancode(),
                down,
            },
        );
    }
}

fn fired(input: &mut InputSystem, cutoff_ms: u64) -> Vec<String> {
    input.update(ms(cutoff_ms));
    let mut names = input
        .events()
        .iter()
        .filter(|e| e.kind == ActionEventKind::Triggered)
        .map(|e| input.map().action_name(e.action).to_owned())
        .collect::<Vec<_>>();
    names.sort();
    names
}

fn mapping() {
    for same_context in [false, true] {
        for consume in [false, true] {
            let mut input = rig(same_context, consume);
            input
                .rebind("rally.keyboard", Source::Key(Key::LeftShift))
                .unwrap();
            tap(&mut input, 4, Key::LeftShift);
            let names = fired(&mut input, 16);
            let case = format!("same_context={same_context} consume={consume}");
            println!("{case} fired={names:?}");
            let expected: &[&str] = if same_context || !consume {
                &["dodge", "rally_here"]
            } else {
                &["rally_here"]
            };
            assert_eq!(names, expected, "M6 LeftShift collision for {case}");
        }
    }
    for before_update in [false, true] {
        let mut input = rig(true, true);
        tap(&mut input, 4, Key::K); // no binding when this press arrived
        if !before_update {
            assert!(fired(&mut input, 6).is_empty(), "K fired on the old map");
        }
        input.rebind("rally.keyboard", Source::Key(Key::K)).unwrap();
        let names = fired(&mut input, 16);
        println!("newly_bound=K rebind_before_update={before_update} fired={names:?}");
        let expected: &[&str] = if before_update { &["rally_here"] } else { &[] };
        assert_eq!(
            names, expected,
            "M6 queued K, rebind_before_update={before_update}"
        );
    }
}

fn combat() -> CombatControls {
    let mut ctrl = CombatControls::with_default_bindings().expect("M6 combat map");
    ctrl.update(ms(0));
    ctrl
}

fn touch_frame(light: bool, unbound_u: bool, repoll: bool) -> CombatControls {
    let mut ctrl = combat();
    ctrl.input_mut().push(
        ms(2),
        RawInput::Touch {
            finger: 0,
            phase: TouchPhase::Down,
            position: Default::default(),
        },
    );
    if light {
        ctrl.set_on_screen(ms(3), Buttons::LIGHT, Default::default());
    }
    if unbound_u {
        let contexts = &ctrl.input().bindings().contexts;
        assert!(
            !contexts
                .iter()
                .flat_map(|c| &c.bindings)
                .any(|b| b.source == Source::Key(Key::U)),
            "the device-noise control requires an unbound U key"
        );
        ctrl.input_mut().push(
            ms(4),
            RawInput::Key {
                scancode: Key::U.scancode(),
                down: true,
            },
        );
    }
    if repoll {
        ctrl.set_on_screen(ms(5), Buttons::LIGHT, Default::default());
    }
    ctrl.update(ms(16));
    ctrl
}

fn touch_attribution() {
    use DeviceKind::{KeyboardMouse, Touch};
    let player = ActorId::from_raw(1).unwrap();
    assert_eq!((Buttons::LIGHT.bits(), Buttons::TOUCH.bits()), (1, 256));
    for (light, unbound_u, repoll, device, expected) in [
        (false, false, false, Touch, (0, 256)),
        (true, false, false, Touch, (1, 257)),
        (true, true, false, KeyboardMouse, (1, 1)),
        (true, true, true, Touch, (1, 257)),
    ] {
        // Both paths advance the latch. Feed each its own identical first step.
        let frame = || touch_frame(light, unbound_u, repoll);
        let next = frame().next_actions(0.0).buttons.bits();
        let mut ctrl = frame();
        let last = ctrl.input().last_device();
        let tick = ctrl.source(0.0).actions(0, &[player]);
        let source = tick.get(player).buttons.bits();
        let case = format!("light={light} unbound_U={unbound_u} repoll={repoll}");
        println!("{case} last_device={last:?} next_actions={next} source={source}");
        assert_eq!(last, Some(device), "M6 last device for {case}");
        assert_eq!((next, source), expected, "M6 button bits for {case}");
    }
}

fn deferred_inputs() {
    #[derive(Debug)]
    enum Boundary {
        Control,
        ReleaseAll,
        Remap,
        PauseResume,
    }
    use Boundary::*;
    for boundary in [Control, ReleaseAll, Remap, PauseResume] {
        let mut ctrl = combat();
        tap(ctrl.input_mut(), 4, Key::J);
        tap(ctrl.input_mut(), 7, Key::J);
        ctrl.update(ms(16));
        assert_eq!(
            ctrl.next_actions(0.0).buttons,
            Buttons::LIGHT,
            "first J tap"
        );
        // Sample W without stepping. The second J and the stick tap are now pending.
        tap(ctrl.input_mut(), 20, Key::W);
        ctrl.update(ms(23));
        match boundary {
            Control => {}
            ReleaseAll => ctrl.input_mut().push(ms(24), RawInput::ReleaseAll),
            Remap => {
                let old = ctrl
                    .input_mut()
                    .rebind("light.keyboard", Source::Key(Key::U))
                    .unwrap();
                assert_eq!(old, Source::Key(Key::J), "M6 default light binding");
            }
            PauseResume => {
                ctrl.set_paused(true);
                ctrl.update(ms(24));
                assert!(ctrl.is_paused(), "M6 failed to enter pause");
                ctrl.set_paused(false);
            }
        }
        let steps = [33, 50, 66].map(|time| {
            ctrl.update(ms(time));
            assert!(!ctrl.is_paused(), "{boundary:?} still paused at {time} ms");
            let a = ctrl.next_actions(0.0);
            (a.buttons, a.stick)
        });
        println!("{boundary:?} (buttons, stick) at [33, 50, 66] ms = {steps:?}");
        assert_eq!(
            steps,
            [
                (Buttons::NONE, Stick::new(0, 127)),
                (Buttons::LIGHT, Stick::CENTER),
                (Buttons::NONE, Stick::CENTER),
            ],
            "M6 deferred W and second J across {boundary:?}"
        );
    }
}

fn main() {
    mapping();
    touch_attribution();
    deferred_inputs();
}
