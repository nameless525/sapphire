//! The whole pipeline, driven with synthetic raw input and timestamps: triggers, chords,
//! context priority and consumption, modifiers, gestures, on-screen controls, rebinding, and
//! the timestamps every action event carries.

use sapphire_input::ActionEventKind::{Canceled, Completed, Started, Triggered};
use sapphire_input::{
    ActionEventKind, ActionId, CaptureFrom, DeviceKind, GamepadFamily, InputMap, InputSystem, Key,
    MAX_FINGERS, MouseButton, PadAxis, PadButton, RawInput, RebindError, Source, Timestamp,
};
use sapphire_math::Vec2;
use sapphire_platform::{
    Event, FingerId, GamepadType, KeyEvent, Keycode, LifecycleEvent, Modifiers, MouseButtonEvent, Scancode,
    TouchDeviceId, TouchEvent, TouchPhase, WindowEvent, WindowId,
};

fn ms(ms: u64) -> Timestamp {
    Timestamp::from_nanos(ms * 1_000_000)
}

/// A map from the inside of a bindings document's `actions` and `contexts` lists.
fn map(actions: &str, contexts: &str) -> InputMap {
    let text = format!(
        r#"(type: "sapphire::input::InputBindings", version: 1, data: (actions: [{actions}], contexts: [{contexts}]))"#
    );
    InputMap::from_ron(&text).unwrap_or_else(|error| panic!("{error}"))
}

type Logged = (String, ActionEventKind, u64);

fn ev(action: &str, kind: ActionEventKind, ms: u64) -> Logged {
    (action.to_owned(), kind, ms)
}

struct Rig {
    input: InputSystem,
}

impl Rig {
    /// A system with `contexts` enabled at priority 0, in order, and a first update at 0 ms.
    fn new(map: InputMap, contexts: &[&str]) -> Self {
        let mut input = InputSystem::new(map);
        for name in contexts {
            let context = input.map().context(name).expect("context");
            input.enable_context(context, 0);
        }
        input.update(ms(0));
        Self { input }
    }

    fn action(&self, name: &str) -> ActionId {
        self.input.map().action(name).expect("action")
    }

    fn push(&mut self, t: u64, input: RawInput) {
        self.input.push(ms(t), input);
    }

    fn key(&mut self, t: u64, scancode: Scancode, down: bool) {
        self.push(t, RawInput::Key { scancode, down });
    }

    fn touch(&mut self, t: u64, finger: usize, phase: TouchPhase, x: f32, y: f32) {
        self.push(t, RawInput::Touch { finger, phase, position: Vec2::new(x, y) });
    }

    /// Updates at `t` and returns the events as (action, kind, ms), checking they are in order.
    fn update(&mut self, t: u64) -> Vec<Logged> {
        self.input.update(ms(t));
        let events = self.input.events();
        assert!(events.windows(2).all(|pair| pair[0].timestamp <= pair[1].timestamp), "events in time order");
        events
            .iter()
            .map(|e| {
                (
                    self.input.map().action_name(e.action).to_owned(),
                    e.kind,
                    e.timestamp.as_nanos() / 1_000_000,
                )
            })
            .collect()
    }

    /// The events of one action only.
    fn update_for(&mut self, t: u64, action: &str) -> Vec<Logged> {
        self.update(t).into_iter().filter(|(name, ..)| name == action).collect()
    }

    fn value(&self, action: &str) -> Vec2 {
        self.input.state(self.action(action)).value()
    }

    fn mouse(&mut self, t: u64, x: f32) {
        self.push(t, RawInput::MouseMotion { delta: Vec2::new(x, 0.0) });
    }

    fn left(&mut self, t: u64, down: bool) {
        self.push(t, RawInput::MouseButton { button: MouseButton::Left, down });
    }

    fn wheel(&mut self, t: u64) {
        self.push(t, RawInput::MouseWheel { delta: Vec2::new(0.0, 1.0) });
    }

    /// A platform touch at the middle of the window, as SDL reports one: by finger id, which
    /// the system maps to a slot.
    fn platform_touch(&mut self, t: u64, id: u64, phase: TouchPhase) {
        self.platform_touch_at(t, id, phase, 0.5);
    }

    /// A platform touch `x` of the way across the window, along its middle.
    fn platform_touch_at(&mut self, t: u64, id: u64, phase: TouchPhase, x: f32) {
        self.input.handle_event(&Event::Touch(TouchEvent {
            timestamp: ms(t),
            window: WindowId::from_raw(1),
            finger: FingerId::new(TouchDeviceId::from_raw(1), id),
            phase,
            x,
            y: 0.5,
            pressure: 1.0,
        }));
    }

    /// The app goes to the background at `t`.
    fn background(&mut self, t: u64) {
        self.input
            .handle_event(&Event::Lifecycle { timestamp: ms(t), event: LifecycleEvent::WillEnterBackground });
    }

    /// The window loses focus at `t`.
    fn focus_lost(&mut self, t: u64) {
        self.input.handle_event(&Event::Window {
            timestamp: ms(t),
            window: WindowId::from_raw(1),
            event: WindowEvent::FocusLost,
        });
    }

    /// A key event as the platform reports one.
    fn platform_key(&mut self, t: u64, scancode: Scancode, down: bool) {
        self.input.handle_event(&Event::Key(KeyEvent {
            timestamp: ms(t),
            window: WindowId::from_raw(1),
            scancode,
            keycode: Keycode(0),
            modifiers: Modifiers::default(),
            down,
            repeat: false,
        }));
    }

    /// The left mouse button's event as the platform reports one.
    fn platform_left(&mut self, t: u64, down: bool) {
        self.input.handle_event(&Event::MouseButton(MouseButtonEvent {
            timestamp: ms(t),
            window: WindowId::from_raw(1),
            button: sapphire_platform::MouseButton::Left,
            down,
            clicks: 1,
            x: 0.0,
            y: 0.0,
        }));
    }

    /// The window loses focus at `t` as SDL 3.4.18 reports it (`SDL_SetKeyboardFocus(NULL)`): an
    /// ordinary key-up for every key still held, then the loss, all before the next frame.
    fn focus_lost_with_keys_held(&mut self, t: u64, held: &[Scancode]) {
        for &scancode in held {
            self.platform_key(t, scancode, false);
        }
        self.focus_lost(t);
    }

    /// Whether `action` fired in the latest update.
    fn fired(&self, action: &str) -> bool {
        self.input.state(self.action(action)).fired()
    }
}

#[test]
fn events_carry_their_device_timestamps_and_a_quick_press_counts() {
    let map = map(
        r#"(name: "jump", kind: Button), (name: "walk", kind: Button)"#,
        r#"(name: "main", bindings: [
            (action: "jump", source: Key(Space), trigger: Pressed),
            (action: "walk", source: Key(W)),
        ])"#,
    );
    let mut rig = Rig::new(map, &["main"]);
    // Everything happens between two frames.
    rig.key(12, Scancode::W, true);
    rig.key(20, Scancode::SPACE, true);
    rig.key(25, Scancode::SPACE, false);
    rig.key(30, Scancode::W, false);
    assert_eq!(
        rig.update(33),
        [
            ev("walk", Started, 12),
            ev("walk", Triggered, 12),
            ev("jump", Started, 20),
            ev("jump", Triggered, 20),
            ev("jump", Completed, 20),
            ev("walk", Completed, 30),
        ]
    );
    let jump = rig.input.state(rig.action("jump"));
    assert!(jump.fired() && !jump.is_triggered(), "pressed this frame, released by its end");
    assert_eq!(rig.update(50), [], "events last one update");
    assert!(!rig.input.state(rig.action("jump")).fired());
}

#[test]
fn timestamps_hand_off_to_the_fixed_step() {
    // A frame loop: pump, update with the frame's time, then hand the triggered events to the
    // frame's first fixed step, which buffers them as intents and judges their age itself.
    let map = map(
        r#"(name: "attack", kind: Button)"#,
        r#"(name: "main", bindings: [(action: "attack", source: Key(J), trigger: Pressed)])"#,
    );
    let mut rig = Rig::new(map, &["main"]);
    let attack = rig.action("attack");
    let mut intents: Vec<Timestamp> = Vec::new();
    let mut frame = |rig: &mut Rig, now: u64| {
        rig.input.update(ms(now));
        intents.extend(
            rig.input
                .events()
                .iter()
                .filter(|e| e.action == attack && e.kind == Triggered)
                .map(|e| e.timestamp),
        );
    };

    rig.key(3, Scancode::J, true);
    rig.key(9, Scancode::J, false);
    rig.key(11, Scancode::J, true);
    // A hitch: the frame runs 80 ms after the presses.
    frame(&mut rig, 91);
    assert_eq!(intents, [ms(3), ms(11)], "both presses, at their own times");
    // So a 100 ms input buffer can still honor the first press, and knows it is 88 ms old.
    let age = ms(91).saturating_duration_since(intents[0]);
    assert_eq!(age.as_millis(), 88);
}

#[test]
fn a_hold_triggers_at_its_press_plus_the_hold_time() {
    let map = map(
        r#"(name: "charge", kind: Button)"#,
        r#"(name: "main", bindings: [(action: "charge", source: Key(J), trigger: Hold(seconds: 0.5))])"#,
    );
    let mut rig = Rig::new(map, &["main"]);
    rig.key(100, Scancode::J, true);
    assert_eq!(rig.update(116), [ev("charge", Started, 100)]);
    // The frame runs late; the event still says when the hold completed.
    assert_eq!(rig.update(650), [ev("charge", Triggered, 600)]);
    assert!(rig.input.state(rig.action("charge")).is_triggered());
    assert_eq!(rig.input.state(rig.action("charge")).since(), ms(600));
    rig.key(700, Scancode::J, false);
    assert_eq!(rig.update(716), [ev("charge", Completed, 700)]);

    // Let go early: canceled.
    rig.key(1000, Scancode::J, true);
    rig.key(1200, Scancode::J, false);
    assert_eq!(rig.update(1216), [ev("charge", Started, 1000), ev("charge", Canceled, 1200)]);
}

#[test]
fn taps_holds_and_double_taps_share_a_key() {
    let map = map(
        r#"(name: "light", kind: Button), (name: "heavy", kind: Button), (name: "dash", kind: Button)"#,
        r#"(name: "main", bindings: [
            (action: "light", source: Key(J), trigger: Tap(seconds: 0.2)),
            (action: "heavy", source: Key(J), trigger: Hold(seconds: 0.5)),
            (action: "dash", source: Key(K), trigger: DoubleTap(seconds: 0.3)),
        ])"#,
    );
    let mut rig = Rig::new(map, &["main"]);
    // A tap: light fires on release, heavy cancels.
    rig.key(100, Scancode::J, true);
    rig.key(250, Scancode::J, false);
    assert_eq!(
        rig.update(266),
        [
            ev("light", Started, 100),
            ev("heavy", Started, 100),
            ev("light", Triggered, 250),
            ev("light", Completed, 250),
            ev("heavy", Canceled, 250),
        ]
    );

    // A hold: the tap runs out at 200 ms, the hold completes at 500 ms.
    rig.key(1000, Scancode::J, true);
    assert_eq!(
        rig.update(1400),
        [ev("light", Started, 1000), ev("heavy", Started, 1000), ev("light", Canceled, 1200)]
    );
    assert_eq!(rig.update(1600), [ev("heavy", Triggered, 1500)]);
    rig.key(1700, Scancode::J, false);
    assert_eq!(rig.update(1716), [ev("heavy", Completed, 1700)]);

    // A double tap fires on the second press.
    rig.key(2000, Scancode::K, true);
    rig.key(2080, Scancode::K, false);
    rig.key(2200, Scancode::K, true);
    rig.key(2250, Scancode::K, false);
    assert_eq!(
        rig.update(2266),
        [ev("dash", Started, 2000), ev("dash", Triggered, 2200), ev("dash", Completed, 2200)]
    );
    // Too slow: the window closes at 300 ms after the first release.
    rig.key(3000, Scancode::K, true);
    rig.key(3050, Scancode::K, false);
    assert_eq!(rig.update(3400), [ev("dash", Started, 3000), ev("dash", Canceled, 3350)]);
}

#[test]
fn chords_gate_their_binding_and_block_the_plain_one() {
    let map = map(
        r#"(name: "save", kind: Button), (name: "back", kind: Button), (name: "ctrl", kind: Button)"#,
        r#"(name: "main", bindings: [
            (action: "save", source: Key(S), trigger: Pressed, chord: "ctrl"),
            (action: "back", source: Key(S), trigger: Pressed),
            (action: "ctrl", source: Key(LeftCtrl)),
        ])"#,
    );
    let mut rig = Rig::new(map, &["main"]);
    let fired = |events: Vec<Logged>| -> Vec<String> {
        events.into_iter().filter(|(_, kind, _)| *kind == Triggered).map(|(name, ..)| name).collect()
    };

    rig.key(10, Scancode::S, true);
    rig.key(20, Scancode::S, false);
    assert_eq!(fired(rig.update(30)), ["back"]);

    rig.key(100, Scancode::LEFT_CTRL, true);
    rig.key(110, Scancode::S, true);
    rig.key(120, Scancode::S, false);
    rig.key(130, Scancode::LEFT_CTRL, false);
    assert_eq!(fired(rig.update(140)), ["ctrl", "save"], "Ctrl+S saves and doesn't go back");

    // S first, then Ctrl: S's press came before the chord, so nothing saves.
    rig.key(200, Scancode::S, true);
    rig.key(210, Scancode::LEFT_CTRL, true);
    assert_eq!(fired(rig.update(220)), ["back", "ctrl"]);
}

#[test]
fn higher_contexts_consume_their_sources() {
    let map = map(
        r#"(name: "confirm", kind: Button), (name: "look", kind: Button, consume: false),
           (name: "jump", kind: Button), (name: "peek", kind: Button)"#,
        r#"(name: "menu", bindings: [
               (action: "confirm", source: Key(Space), trigger: Pressed),
               (action: "look", source: Key(L), trigger: Pressed),
           ]),
           (name: "explore", bindings: [
               (action: "jump", source: Key(Space), trigger: Pressed),
               (action: "peek", source: Key(L), trigger: Pressed),
           ])"#,
    );
    let mut input = InputSystem::new(map);
    let (menu, explore) =
        (input.map().context("menu").expect("menu"), input.map().context("explore").expect("explore"));
    input.enable_context(explore, 0);
    input.enable_context(menu, 10);
    let mut rig = Rig { input };
    let tap = |rig: &mut Rig, t: u64, key: Scancode| -> Vec<String> {
        rig.key(t, key, true);
        rig.key(t + 5, key, false);
        let mut fired: Vec<_> = rig
            .update(t + 10)
            .into_iter()
            .filter(|(_, kind, _)| *kind == Triggered)
            .map(|(name, ..)| name)
            .collect();
        fired.sort();
        fired
    };

    assert_eq!(tap(&mut rig, 10, Scancode::SPACE), ["confirm"], "the menu consumes Space");
    assert_eq!(
        tap(&mut rig, 30, Scancode::L),
        ["look", "peek"],
        "a non-consuming action passes its source on"
    );

    rig.input.disable_context(menu);
    assert_eq!(tap(&mut rig, 50, Scancode::SPACE), ["jump"]);

    // Equal priorities stack: the most recently enabled wins.
    rig.input.enable_context(menu, 0);
    assert_eq!(tap(&mut rig, 70, Scancode::SPACE), ["confirm"]);
    rig.input.enable_context(explore, 0);
    assert_eq!(tap(&mut rig, 90, Scancode::SPACE), ["jump"]);
}

#[test]
fn a_context_coming_back_sees_no_press_in_what_is_still_held() {
    // Pausing with a button down, or the key that closes a menu still down as play returns: the
    // button isn't pressed again until it lets go. A plain `Down` reads the level instead, which is
    // what a stick wants.
    let map = map(
        r#"(name: "attack", kind: Button), (name: "walk", kind: Button)"#,
        r#"(name: "play", bindings: [
            (action: "attack", source: Key(J), trigger: DownFromPress),
            (action: "walk", source: Key(W)),
        ]), (name: "menu", bindings: [])"#,
    );
    let mut rig = Rig::new(map, &["play"]);
    let play = rig.input.map().context("play").expect("play");
    rig.key(1, Scancode::J, true);
    rig.key(2, Scancode::W, true);
    assert_eq!(
        rig.update(16),
        [
            ev("attack", Started, 1),
            ev("attack", Triggered, 1),
            ev("walk", Started, 2),
            ev("walk", Triggered, 2),
        ]
    );

    rig.input.disable_context(play);
    assert_eq!(rig.update(32), [ev("attack", Completed, 16), ev("walk", Completed, 16)]);
    rig.input.enable_context(play, 0);
    assert_eq!(rig.update(48), [ev("walk", Started, 32), ev("walk", Triggered, 32)], "only the level");

    rig.key(50, Scancode::J, false);
    assert_eq!(rig.update(64), [], "nothing to release");
    rig.key(70, Scancode::J, true);
    assert_eq!(rig.update(80), [ev("attack", Started, 70), ev("attack", Triggered, 70)], "a real press");
}

#[test]
fn context_switches_ignore_held_presses_and_complete_what_they_remove() {
    let map = map(
        r#"(name: "pause", kind: Button), (name: "close", kind: Button), (name: "walk", kind: Button)"#,
        r#"(name: "game", bindings: [
               (action: "pause", source: Key(Escape), trigger: Pressed),
               (action: "walk", source: Key(W)),
           ]),
           (name: "menu", bindings: [(action: "close", source: Key(Escape), trigger: Pressed)])"#,
    );
    let mut rig = Rig::new(map, &["game"]);
    rig.key(10, Scancode::W, true);
    rig.key(20, Scancode::ESCAPE, true);
    assert_eq!(
        rig.update_for(30, "pause"),
        [ev("pause", Started, 20), ev("pause", Triggered, 20), ev("pause", Completed, 20)]
    );

    // Pausing opens the menu while Escape is still down: it must not close it at once.
    let menu = rig.input.map().context("menu").expect("menu");
    rig.input.enable_context(menu, 10);
    assert_eq!(rig.update(40), []);
    rig.key(50, Scancode::ESCAPE, false);
    rig.key(60, Scancode::ESCAPE, true);
    assert_eq!(
        rig.update_for(70, "close"),
        [ev("close", Started, 60), ev("close", Triggered, 60), ev("close", Completed, 60)]
    );

    // Disabling the game context completes its held walk, as of the update that applies it.
    let game = rig.input.map().context("game").expect("game");
    rig.input.disable_context(game);
    assert_eq!(rig.update(80), [ev("walk", Completed, 70)]);
}

#[test]
fn modifiers_shape_values_in_the_pipeline() {
    let map = map(
        r#"(name: "move", kind: Axis2D), (name: "spin", kind: Axis1D)"#,
        r#"(name: "main", bindings: [
            (action: "move", source: Key(W), modifiers: [Swizzle]),
            (action: "move", source: Key(S), modifiers: [Swizzle, Negate(Y)]),
            (action: "move", source: Key(A), modifiers: [Negate(X)]),
            (action: "move", source: Key(D)),
            (action: "move", source: PadStick(Left), modifiers: [DeadZone(lower: 0.2)]),
            (action: "spin", source: Key(R), modifiers: [Scale((2.0, 0.0)), ScaleByDeltaTime]),
        ])"#,
    );
    let mut rig = Rig::new(map, &["main"]);
    rig.key(1, Scancode::W, true);
    rig.key(2, Scancode::D, true);
    rig.update(10);
    assert_eq!(rig.value("move"), Vec2::new(1.0, 1.0), "W and D add up");

    rig.key(11, Scancode::W, false);
    rig.key(12, Scancode::D, false);
    rig.push(13, RawInput::GamepadAdded { pad: 0, kind: GamepadType::XboxOne });
    // SDL's -0.6 is up; a radial dead zone from 0.2 maps 0.6 to 0.5.
    rig.push(14, RawInput::PadAxis { pad: 0, axis: PadAxis::LeftY, value: -0.6 });
    rig.update(20);
    let value = rig.value("move");
    assert!((value - Vec2::new(0.0, 0.5)).length() < 1e-5, "{value}");
    rig.push(21, RawInput::PadAxis { pad: 0, axis: PadAxis::LeftY, value: -0.1 });
    rig.update(30);
    assert_eq!(rig.value("move"), Vec2::ZERO, "inside the dead zone");

    // Rates scale by the update's length: 50 ms at 2 per second, then clamped to 100 ms.
    rig.key(31, Scancode::R, true);
    rig.update(80);
    assert!((rig.value("spin").x - 0.1).abs() < 1e-5);
    rig.update(580);
    assert!(
        (rig.value("spin").x - 0.2).abs() < 1e-5,
        "a long update counts as {:?}",
        sapphire_input::MAX_UPDATE_DELTA
    );
}

#[test]
fn motion_sums_per_update_and_completes_when_it_stops() {
    let map = map(
        r#"(name: "look", kind: Axis2D), (name: "zoom", kind: Axis1D)"#,
        r#"(name: "main", bindings: [
            (action: "look", source: MouseMotion),
            (action: "zoom", source: MouseWheel),
        ])"#,
    );
    let mut rig = Rig::new(map, &["main"]);
    rig.push(5, RawInput::MouseMotion { delta: Vec2::new(1.0, 2.0) });
    rig.push(10, RawInput::MouseMotion { delta: Vec2::new(3.0, 4.0) });
    assert_eq!(
        rig.update(16),
        [ev("look", Started, 5), ev("look", Triggered, 5)],
        "starts at its first motion"
    );
    assert_eq!(rig.value("look"), Vec2::new(4.0, -6.0), "the update's motion, +y up");
    rig.push(20, RawInput::MouseMotion { delta: Vec2::new(1.0, 0.0) });
    assert_eq!(rig.update(32), [], "still moving");
    assert_eq!(rig.value("look"), Vec2::new(1.0, 0.0));
    assert_eq!(rig.update(48), [ev("look", Completed, 48)]);

    rig.push(50, RawInput::MouseWheel { delta: Vec2::new(0.0, 2.0) });
    rig.update(64);
    assert_eq!(rig.value("zoom"), Vec2::new(2.0, 0.0));
}

#[test]
fn touch_gestures_drive_actions() {
    let map = map(
        r#"(name: "orbit", kind: Axis2D), (name: "zoom", kind: Axis1D), (name: "dodge", kind: Button),
           (name: "slow", kind: Button), (name: "stop", kind: Button)"#,
        r#"(name: "main", bindings: [
            (action: "orbit", source: Touch(Drag)),
            (action: "zoom", source: Touch(Pinch)),
            (action: "dodge", source: Touch(Swipe(Right)), trigger: Pressed),
            (action: "slow", source: Touch(Press), trigger: DoubleTap(seconds: 0.3)),
            (action: "stop", source: Touch(Press), trigger: Hold(seconds: 0.5)),
        ])"#,
    );
    let mut rig = Rig::new(map, &["main"]);

    // Drag: the finger moves past the slop, so the press cancels instead of releasing.
    rig.touch(10, 0, TouchPhase::Down, 100.0, 100.0);
    rig.touch(20, 0, TouchPhase::Moved, 104.0, 97.0);
    rig.touch(30, 0, TouchPhase::Moved, 130.0, 95.0);
    let events = rig.update(33);
    assert!(events.contains(&ev("orbit", Started, 20)));
    assert!(events.contains(&ev("stop", Canceled, 30)) && events.contains(&ev("slow", Canceled, 30)));
    assert_eq!(rig.value("orbit"), Vec2::new(30.0, 5.0));
    rig.touch(40, 0, TouchPhase::Up, 130.0, 95.0);
    assert_eq!(rig.update_for(50, "orbit"), [ev("orbit", Completed, 50)]);

    // Pinch: 100 points apart, spread to 200.
    rig.touch(100, 0, TouchPhase::Down, 100.0, 100.0);
    rig.touch(110, 1, TouchPhase::Down, 200.0, 100.0);
    rig.touch(120, 1, TouchPhase::Moved, 300.0, 100.0);
    rig.update(133);
    assert!((rig.value("zoom").x - 2f32.ln()).abs() < 1e-5);
    rig.touch(140, 0, TouchPhase::Up, 100.0, 100.0);
    rig.touch(150, 1, TouchPhase::Up, 300.0, 100.0);
    rig.update(166);

    // A swipe to the right dodges when the finger lifts.
    rig.touch(1000, 0, TouchPhase::Down, 100.0, 100.0);
    rig.touch(1050, 0, TouchPhase::Moved, 200.0, 100.0);
    rig.touch(1100, 0, TouchPhase::Up, 200.0, 100.0);
    assert_eq!(
        rig.update_for(1116, "dodge"),
        [ev("dodge", Started, 1100), ev("dodge", Triggered, 1100), ev("dodge", Completed, 1100)]
    );

    // A double tap, then a long press.
    for (t, phase) in
        [(2000, TouchPhase::Down), (2050, TouchPhase::Up), (2150, TouchPhase::Down), (2200, TouchPhase::Up)]
    {
        rig.touch(t, 0, phase, 500.0, 250.0);
    }
    assert!(rig.update_for(2216, "slow").contains(&ev("slow", Triggered, 2150)));
    rig.touch(3000, 0, TouchPhase::Down, 500.0, 250.0);
    assert_eq!(rig.update_for(3600, "stop"), [ev("stop", Started, 3000), ev("stop", Triggered, 3500)]);
}

/// Review PLT-003, through the bindings: a stroke that ends past the slop with no move to get there
/// isn't a tap, and its drag is whole.
#[test]
fn a_lift_ends_its_stroke_for_every_gesture() {
    let map = map(
        r#"(name: "tap", kind: Button), (name: "orbit", kind: Axis2D), (name: "swipe", kind: Button), (name: "zoom", kind: Axis1D)"#,
        r#"(name: "main", bindings: [
            (action: "tap", source: Touch(Press), trigger: Tap(seconds: 0.3)),
            (action: "orbit", source: Touch(Drag)),
            (action: "swipe", source: Touch(Swipe(Right)), trigger: Pressed),
            (action: "zoom", source: Touch(Pinch)),
        ])"#,
    );
    let mut rig = Rig::new(map, &["main"]);
    rig.touch(10, 0, TouchPhase::Down, 100.0, 100.0);
    rig.touch(20, 0, TouchPhase::Moved, 105.0, 100.0);
    rig.touch(30, 0, TouchPhase::Up, 200.0, 100.0);
    let events = rig.update(40);
    assert!(!events.contains(&ev("tap", Triggered, 30)), "a 100 point stroke isn't a tap: {events:?}");
    assert!(events.contains(&ev("swipe", Triggered, 30)), "{events:?}");
    assert_eq!(rig.value("orbit"), Vec2::new(100.0, 0.0), "the whole way");
    rig.update(50);

    // A plain tap is still one.
    rig.touch(60, 0, TouchPhase::Down, 100.0, 100.0);
    rig.touch(70, 0, TouchPhase::Up, 100.0, 100.0);
    assert!(rig.update(80).contains(&ev("tap", Triggered, 70)));
    assert_eq!(rig.value("orbit"), Vec2::ZERO, "and no drag");
    rig.update(90);

    // A pinch's last spread.
    rig.touch(100, 0, TouchPhase::Down, 100.0, 100.0);
    rig.touch(110, 1, TouchPhase::Down, 200.0, 100.0);
    rig.touch(120, 1, TouchPhase::Up, 300.0, 100.0);
    rig.update(130);
    assert!((rig.value("zoom").x - 2f32.ln()).abs() < 1e-5);
}

#[test]
fn the_last_used_device_follows_the_player() {
    let map = map(r#"(name: "a", kind: Button)"#, r#"(name: "main", bindings: [])"#);
    let mut rig = Rig::new(map, &["main"]);
    assert_eq!(rig.input.last_device(), None);
    rig.key(1, Scancode::A, true);
    rig.update(10);
    assert_eq!(rig.input.last_device(), Some(DeviceKind::KeyboardMouse));

    rig.push(11, RawInput::GamepadAdded { pad: 2, kind: GamepadType::PlayStation5 });
    rig.push(12, RawInput::PadAxis { pad: 2, axis: PadAxis::LeftX, value: 0.1 });
    rig.update(20);
    assert_eq!(rig.input.last_device(), Some(DeviceKind::KeyboardMouse), "stick drift isn't use");
    assert_eq!(rig.input.gamepads(), 1);
    rig.push(21, RawInput::PadButton { pad: 2, button: PadButton::South, down: true });
    rig.update(30);
    assert_eq!(rig.input.last_device(), Some(DeviceKind::Gamepad(GamepadFamily::PlayStation)));

    rig.touch(31, 0, TouchPhase::Down, 10.0, 10.0);
    rig.update(40);
    assert_eq!(rig.input.last_device(), Some(DeviceKind::Touch));
    rig.push(41, RawInput::MouseMotion { delta: Vec2::new(1.0, 0.0) });
    rig.update(50);
    assert_eq!(rig.input.last_device(), Some(DeviceKind::KeyboardMouse));
}

/// A finger on an on-screen control never reaches the input system as a touch, and is still who's
/// playing: rumble and the controls themselves ask this. Reading zero, as an idle HUD does each frame,
/// is nobody's use.
#[test]
fn an_on_screen_control_in_use_takes_over_from_the_pad() {
    use sapphire_platform::{Event, GamepadButton, GamepadEvent, GamepadId};

    let map = map(
        r#"(name: "stick", kind: Axis2D)"#,
        r#"(name: "main", bindings: [(action: "stick", source: Virtual("stick"))])"#,
    );
    let mut rig = Rig::new(map, &["main"]);
    let stick = rig.input.map().virtual_control("stick").expect("bound");
    let pad = GamepadId::from_raw(8);
    let send = |rig: &mut Rig, t: u64, event| {
        rig.input.handle_event(&Event::Gamepad { timestamp: ms(t), gamepad: pad, event });
    };
    let button = |down| GamepadEvent::Button { button: GamepadButton::South, down };
    send(&mut rig, 1, GamepadEvent::Added { kind: GamepadType::XboxOne });
    send(&mut rig, 2, button(true));
    rig.update(10);
    assert_eq!(rig.input.active_gamepad(), Some(pad), "the pad's in use");

    rig.input.inject(stick, Vec2::ZERO, ms(11));
    rig.update(20);
    assert_eq!(rig.input.active_gamepad(), Some(pad), "a control at rest says nothing");

    rig.input.inject(stick, Vec2::X, ms(21));
    rig.update(30);
    assert_eq!(rig.input.last_device(), Some(DeviceKind::Touch));
    assert_eq!(rig.input.active_gamepad(), None, "a pad on the desk stays still");

    rig.input.inject(stick, Vec2::ZERO, ms(31));
    send(&mut rig, 32, button(false));
    send(&mut rig, 33, button(true));
    rig.update(40);
    assert_eq!(rig.input.active_gamepad(), Some(pad), "and it comes back with the next press");
}

/// Rumble goes to the pad in the player's hands, so one left on the desk stays still.
#[test]
fn the_active_gamepad_is_the_pad_in_use() {
    use sapphire_platform::{Event, GamepadButton, GamepadEvent, GamepadId};

    let map = map(r#"(name: "a", kind: Button)"#, r#"(name: "main", bindings: [])"#);
    let mut rig = Rig::new(map, &["main"]);
    let (first, second) = (GamepadId::from_raw(8), GamepadId::from_raw(9));
    let added = GamepadEvent::Added { kind: GamepadType::XboxOne };
    let press = GamepadEvent::Button { button: GamepadButton::South, down: true };
    let send = |rig: &mut Rig, t: u64, gamepad, event| {
        rig.input.handle_event(&Event::Gamepad { timestamp: ms(t), gamepad, event });
    };
    send(&mut rig, 1, first, added);
    send(&mut rig, 2, second, added);
    rig.update(10);
    assert_eq!(rig.input.active_gamepad(), None, "connected, and nobody's used either");

    send(&mut rig, 11, second, press);
    rig.update(20);
    assert_eq!(rig.input.active_gamepad(), Some(second));
    rig.key(21, Scancode::A, true);
    rig.update(30);
    assert_eq!(rig.input.active_gamepad(), None, "the keyboard has no motors");

    send(&mut rig, 31, first, press);
    rig.update(40);
    assert_eq!(rig.input.active_gamepad(), Some(first));
    send(&mut rig, 41, first, GamepadEvent::Removed);
    rig.update(50);
    assert_eq!(rig.input.active_gamepad(), None, "it's gone");
}

#[test]
fn on_screen_controls_inject_through_their_bindings() {
    let map = map(
        r#"(name: "dodge", kind: Button), (name: "move", kind: Axis2D)"#,
        r#"(name: "main", bindings: [
            (action: "dodge", source: Virtual("dodge"), trigger: Pressed),
            (action: "move", source: Virtual("stick"), modifiers: [DeadZone(lower: 0.1)]),
        ])"#,
    );
    let mut rig = Rig::new(map, &["main"]);
    let dodge = rig.input.map().virtual_control("dodge").expect("dodge");
    let stick = rig.input.map().virtual_control("stick").expect("stick");
    rig.input.inject(dodge, Vec2::X, ms(10));
    rig.input.inject(stick, Vec2::new(0.0, 1.0), ms(12));
    rig.input.inject(dodge, Vec2::ZERO, ms(14));
    assert_eq!(
        rig.update_for(16, "dodge"),
        [ev("dodge", Started, 10), ev("dodge", Triggered, 10), ev("dodge", Completed, 10)]
    );
    assert_eq!(rig.value("move"), Vec2::new(0.0, 1.0));
}

/// A finger the OS took back, as a pad that disconnects: nothing a release would fire fires, and other
/// devices' sequences carry on.
#[test]
fn an_on_screen_control_canceled_fires_nothing_a_release_would() {
    let map = map(
        r#"(name: "tap", kind: Button), (name: "twice", kind: Button)"#,
        r#"(name: "main", bindings: [
            (action: "tap", source: Virtual("tap"), trigger: Tap(seconds: 0.2)),
            (action: "twice", source: Key(J), trigger: DoubleTap(seconds: 0.5)),
        ])"#,
    );
    let mut rig = Rig::new(map, &["main"]);
    let tap = rig.input.map().virtual_control("tap").expect("tap");

    rig.input.inject(tap, Vec2::X, ms(10));
    rig.input.inject(tap, Vec2::ZERO, ms(20));
    let fired = rig.update_for(30, "tap");
    assert!(fired.contains(&ev("tap", Triggered, 20)), "lifted, it's a tap: {fired:?}");

    rig.key(40, Scancode::J, true);
    rig.key(45, Scancode::J, false);
    rig.update(50);
    rig.input.inject(tap, Vec2::X, ms(60));
    rig.input.cancel_virtual(tap, ms(70));
    let fired = rig.update_for(80, "tap");
    assert!(!fired.iter().any(|(_, kind, _)| *kind == Triggered), "taken back, it's nothing: {fired:?}");
    assert_eq!(rig.value("tap"), Vec2::ZERO);

    rig.key(90, Scancode::J, true);
    let fired = rig.update_for(100, "twice");
    assert!(fired.contains(&ev("twice", Triggered, 90)), "the key's first tap is still armed: {fired:?}");

    // Canceling what's already let go does nothing at all.
    rig.input.cancel_virtual(tap, ms(110));
    assert_eq!(rig.update_for(120, "tap"), []);
}

#[test]
fn bindings_rebind_by_name_and_capture_the_next_press() {
    let map = map(
        r#"(name: "jump", kind: Button)"#,
        r#"(name: "main", bindings: [(action: "jump", source: Key(Space), trigger: Pressed, name: "jump.keyboard")])"#,
    );
    let mut rig = Rig::new(map, &["main"]);
    // Rebinding UI: capture what the player presses next. The press is a choice, not input.
    rig.input.capture_next(CaptureFrom::Anything);
    rig.key(10, Scancode::J, true);
    assert_eq!(rig.update(20), []);
    let captured = rig.input.take_captured().expect("captured a key");
    assert_eq!(captured, Source::Key(Key::J));
    assert_eq!(rig.input.rebind("jump.keyboard", captured).expect("rebind"), Source::Key(Key::Space));

    rig.key(30, Scancode::J, false);
    rig.key(40, Scancode::SPACE, true);
    rig.key(50, Scancode::J, true);
    assert_eq!(
        rig.update_for(60, "jump"),
        [ev("jump", Started, 50), ev("jump", Triggered, 50), ev("jump", Completed, 50)]
    );
    assert_eq!(rig.input.bindings().contexts[0].bindings[0].source, Source::Key(Key::J));
    assert!(matches!(rig.input.rebind("dodge", Source::Key(Key::K)), Err(RebindError::UnknownBinding(_))));
}

/// A remap screen's capture takes only its own device's presses: the rest are input as ever, so a key can
/// still back out while a pad's button is awaited.
#[test]
fn a_capture_takes_only_the_devices_it_asks_for() {
    let map = map(
        r#"(name: "back", kind: Button)"#,
        r#"(name: "main", bindings: [(action: "back", source: Key(Escape), trigger: Pressed)])"#,
    );
    let mut rig = Rig::new(map, &["main"]);
    rig.push(1, RawInput::GamepadAdded { pad: 0, kind: GamepadType::XboxOne });
    rig.update(5);
    rig.input.capture_next(CaptureFrom::Gamepad);
    assert!(rig.input.is_capturing());
    rig.key(10, Scancode::ESCAPE, true);
    rig.key(15, Scancode::ESCAPE, false);
    rig.push(20, RawInput::PadButton { pad: 0, button: PadButton::North, down: true });
    let events = rig.update(30);
    assert!(events.contains(&ev("back", Triggered, 10)), "the key is input: {events:?}");
    assert_eq!(rig.input.take_captured(), Some(Source::Pad(PadButton::North)));
    assert!(!rig.input.is_capturing());

    // Keys alone: a mouse button is input, and a canceled capture takes nothing.
    rig.input.capture_next(CaptureFrom::Keyboard);
    rig.push(40, RawInput::MouseButton { button: MouseButton::Left, down: true });
    rig.update(50);
    assert_eq!(rig.input.take_captured(), None);
    rig.input.cancel_capture();
    rig.key(60, Scancode::J, true);
    rig.update(70);
    assert_eq!(rig.input.take_captured(), None, "canceled");
}

/// A toggle latches its action from one press to the next, as holding the button between them would: the
/// same phases, at the same instants.
#[test]
fn a_toggle_holds_from_one_press_to_the_next() {
    let actions = r#"(name: "guard", kind: Button)"#;
    let toggled = map(
        actions,
        r#"(name: "main", bindings: [
            (action: "guard", source: Key(G), trigger: Toggle),
            (action: "guard", source: Pad(East), trigger: Toggle),
        ])"#,
    );
    let held = map(
        actions,
        r#"(name: "main", bindings: [(action: "guard", source: Key(G), trigger: DownFromPress)])"#,
    );

    let mut toggle = Rig::new(toggled, &["main"]);
    toggle.key(10, Scancode::G, true);
    toggle.key(20, Scancode::G, false);
    assert_eq!(toggle.update_for(30, "guard"), [ev("guard", Started, 10), ev("guard", Triggered, 10)]);
    assert!(toggle.input.state(toggle.action("guard")).is_triggered(), "latched with the key up");
    assert_eq!(toggle.update_for(500, "guard"), [], "time alone lets nothing go");
    toggle.key(600, Scancode::G, true);
    assert_eq!(toggle.update_for(610, "guard"), [ev("guard", Completed, 600)]);
    toggle.key(620, Scancode::G, false);
    assert_eq!(toggle.update_for(630, "guard"), []);

    let mut hold = Rig::new(held, &["main"]);
    hold.key(10, Scancode::G, true);
    assert_eq!(hold.update_for(30, "guard"), [ev("guard", Started, 10), ev("guard", Triggered, 10)]);
    hold.key(600, Scancode::G, false);
    assert_eq!(hold.update_for(610, "guard"), [ev("guard", Completed, 600)]);

    // The latch is the action's: the pad lets go what the key latched.
    toggle.key(700, Scancode::G, true);
    toggle.push(710, RawInput::GamepadAdded { pad: 0, kind: GamepadType::XboxOne });
    toggle.push(720, RawInput::PadButton { pad: 0, button: PadButton::East, down: true });
    assert_eq!(
        toggle.update_for(730, "guard"),
        [ev("guard", Started, 700), ev("guard", Triggered, 700), ev("guard", Completed, 720)]
    );

    // It lets go with everything, as a held key does, and a pad leaving lets nothing go.
    toggle.key(740, Scancode::G, false);
    toggle.push(745, RawInput::PadButton { pad: 0, button: PadButton::East, down: false });
    toggle.key(750, Scancode::G, true);
    toggle.push(760, RawInput::GamepadRemoved { pad: 0 });
    assert_eq!(toggle.update_for(770, "guard"), [ev("guard", Started, 750), ev("guard", Triggered, 750)]);
    toggle.focus_lost(800);
    assert_eq!(toggle.update_for(810, "guard"), [ev("guard", Completed, 800)]);

    // And with its context: one that comes back finds it let go.
    toggle.key(820, Scancode::G, false);
    toggle.key(830, Scancode::G, true);
    toggle.update(840);
    let main = toggle.input.map().context("main").unwrap();
    toggle.input.disable_context(main);
    assert_eq!(toggle.update_for(850, "guard"), [ev("guard", Completed, 840)]);
    toggle.input.enable_context(main, 0);
    toggle.key(860, Scancode::G, false);
    assert_eq!(toggle.update_for(870, "guard"), [], "the key held over the return isn't a press");
}

#[test]
fn only_a_button_toggles() {
    let text = r#"(type: "sapphire::input::InputBindings", version: 1, data: (actions: [(name: "move", kind: Axis2D)],
        contexts: [(name: "main", bindings: [(action: "move", source: Key(W), trigger: Toggle)])]))"#;
    let refused = InputMap::from_ron(text).expect_err("an axis can't latch");
    assert!(refused.to_string().contains("toggle"), "{refused}");
}

/// Let go by the app, a latched toggle completes before the next update's input, so that a press in it latches
/// again. With nothing latched, nothing happens.
#[test]
fn a_toggle_the_app_lets_go_is_latched_by_the_next_press() {
    let map = map(
        r#"(name: "guard", kind: Button)"#,
        r#"(name: "main", bindings: [(action: "guard", source: Key(G), trigger: Toggle)])"#,
    );
    let mut rig = Rig::new(map, &["main"]);
    let guard = rig.action("guard");
    rig.input.release_toggle(guard);
    assert_eq!(rig.update(5), []);
    rig.key(10, Scancode::G, true);
    rig.key(20, Scancode::G, false);
    assert_eq!(rig.update(30), [ev("guard", Started, 10), ev("guard", Triggered, 10)]);
    rig.input.release_toggle(guard);
    rig.key(40, Scancode::G, true);
    assert_eq!(
        rig.update(50),
        [ev("guard", Completed, 30), ev("guard", Started, 40), ev("guard", Triggered, 40)]
    );
}

/// On-screen controls and device events take two roads to the queue, so what's pushed later can have
/// happened earlier. An update plays it all in time order, and pushes at one instant as they came.
#[test]
fn an_update_plays_its_input_in_time_order() {
    let map = map(
        r#"(name: "thumb", kind: Button), (name: "key", kind: Button)"#,
        r#"(name: "main", bindings: [
            (action: "thumb", source: Virtual("thumb"), trigger: Pressed),
            (action: "key", source: Key(J), trigger: Pressed),
        ])"#,
    );
    let mut rig = Rig::new(map, &["main"]);
    let thumb = rig.input.map().virtual_control("thumb").expect("thumb");
    rig.key(30, Scancode::J, true);
    rig.input.inject(thumb, Vec2::X, ms(20));
    assert_eq!(
        rig.update(40),
        [
            ev("thumb", Started, 20),
            ev("thumb", Triggered, 20),
            ev("thumb", Completed, 20),
            ev("key", Started, 30),
            ev("key", Triggered, 30),
            ev("key", Completed, 30),
        ]
    );

    // Off, on and off at one instant are still that, in that order: one press.
    rig.input.inject(thumb, Vec2::ZERO, ms(50));
    rig.input.inject(thumb, Vec2::X, ms(50));
    rig.input.inject(thumb, Vec2::ZERO, ms(50));
    assert_eq!(
        rig.update(60),
        [ev("thumb", Started, 50), ev("thumb", Triggered, 50), ev("thumb", Completed, 50)]
    );
}

/// Review PLT-002: an on-screen control is its name for as long as the system runs. Attack is the map's
/// first on-screen control and dodge its second, and rebinding attack's binding away used to make dodge
/// the first.
fn two_on_screen_verbs() -> Rig {
    let map = map(
        r#"(name: "attack", kind: Button), (name: "dodge", kind: Button), (name: "jump", kind: Button)"#,
        r#"(name: "main", bindings: [
            (action: "attack", source: Virtual("attack"), trigger: DownFromPress, name: "attack.touch"),
            (action: "dodge", source: Virtual("dodge"), name: "dodge.touch"),
            (action: "jump", source: Key(Space), trigger: Pressed, name: "jump.keyboard"),
        ])"#,
    );
    Rig::new(map, &["main"])
}

#[test]
fn input_queued_before_a_rebind_still_means_its_own_control() {
    // A press waiting for the update, whose binding moves to a key before it comes.
    let mut rig = two_on_screen_verbs();
    let attack = rig.input.map().virtual_control("attack").expect("attack");
    rig.input.inject(attack, Vec2::X, ms(10));
    rig.input.rebind("attack.touch", Source::Key(Key::J)).expect("rebind");
    let fired = rig.update(20);
    assert_eq!(fired, [], "nothing reads that control now, and it isn't dodge");

    // A cancel waiting for the update, with dodge held.
    let mut rig = two_on_screen_verbs();
    let attack = rig.input.map().virtual_control("attack").expect("attack");
    let dodge = rig.input.map().virtual_control("dodge").expect("dodge");
    rig.input.inject(dodge, Vec2::X, ms(10));
    rig.update(20);
    assert_eq!(rig.value("dodge"), Vec2::X);
    rig.input.cancel_virtual(attack, ms(30));
    rig.input.rebind("attack.touch", Source::Key(Key::J)).expect("rebind");
    rig.update(40);
    assert_eq!(rig.value("dodge"), Vec2::X, "the cancel was attack's");
}

#[test]
fn handles_taken_before_a_rebind_keep_their_meaning() {
    let mut rig = two_on_screen_verbs();
    let attack = rig.input.map().virtual_control("attack").expect("attack");
    let dodge = rig.input.map().virtual_control("dodge").expect("dodge");
    let action = rig.action("dodge");
    let context = rig.input.map().context("main");
    rig.input.rebind("attack.touch", Source::Key(Key::J)).expect("rebind");
    assert_eq!((rig.action("dodge"), rig.input.map().context("main")), (action, context));
    rig.update(10);

    rig.input.inject(dodge, Vec2::X, ms(20));
    let fired = rig.update_for(30, "dodge");
    assert!(fired.contains(&ev("dodge", Triggered, 20)), "{fired:?}");
    assert_eq!(rig.input.map().virtual_control("dodge"), Some(dodge));
    rig.input.inject(dodge, Vec2::ZERO, ms(40));
    rig.update(50);

    // Attack's handle reads nothing for now, and reaches nobody else.
    rig.input.inject(attack, Vec2::X, ms(60));
    assert_eq!(rig.update(70), []);
    rig.input.inject(attack, Vec2::ZERO, ms(80));
    rig.update(90);

    // A control new to the map takes a number of its own, and the old handle stays out of it.
    rig.input.rebind("attack.touch", Source::Virtual("strike".into())).expect("rebind");
    let strike = rig.input.map().virtual_control("strike").expect("strike");
    assert!(strike != attack && strike != dodge);
    rig.update(100);
    rig.input.inject(attack, Vec2::X, ms(110));
    assert_eq!(rig.update(120), [], "its binding reads `strike` now");
    rig.input.inject(attack, Vec2::ZERO, ms(130));
    rig.input.inject(strike, Vec2::X, ms(140));
    let fired = rig.update_for(150, "attack");
    assert!(fired.contains(&ev("attack", Triggered, 140)), "{fired:?}");

    // And back: the name it had, the number it had.
    rig.input.rebind("attack.touch", Source::Virtual("attack".into())).expect("rebind");
    assert_eq!(rig.input.map().virtual_control("attack"), Some(attack));
}

#[test]
fn a_control_held_through_a_rebind_is_still_held_and_no_new_press() {
    let mut rig = two_on_screen_verbs();
    let attack = rig.input.map().virtual_control("attack").expect("attack");
    let dodge = rig.input.map().virtual_control("dodge").expect("dodge");
    rig.input.inject(attack, Vec2::X, ms(10));
    rig.input.inject(dodge, Vec2::X, ms(11));
    let fired = rig.update_for(20, "attack");
    assert!(fired.contains(&ev("attack", Triggered, 10)), "{fired:?}");

    // On-screen controls are injected on their edges alone, so nothing would tell it again.
    rig.input.rebind("jump.keyboard", Source::Key(Key::K)).expect("rebind");
    let fired = rig.update_for(30, "attack");
    assert!(!fired.iter().any(|(_, kind, _)| *kind == Triggered), "not a new press: {fired:?}");
    assert_eq!(rig.value("dodge"), Vec2::X, "a level reads on: a `Down` binding is the stick's shape");

    rig.input.inject(attack, Vec2::ZERO, ms(40));
    assert_eq!(rig.update_for(50, "attack"), [], "let go, it fires nothing");
    rig.input.inject(attack, Vec2::X, ms(60));
    let fired = rig.update_for(70, "attack");
    assert!(fired.contains(&ev("attack", Triggered, 60)), "pressed again, it counts: {fired:?}");
}

/// An axis reports only as it moves, so one held through a loss of focus says so with its first jitter
/// on the way back, and that's the same hold rather than a press. It's what a binding entering with it
/// held sees: edge triggers wait for it to let go, and a level reads on.
#[test]
fn an_axis_held_through_a_loss_comes_back_as_held_not_pressed() {
    let map = map(
        r#"(name: "fire", kind: Button), (name: "walk", kind: Axis1D), (name: "look", kind: Axis2D)"#,
        r#"(name: "main", bindings: [
            (action: "fire", source: PadAxis(RightTrigger), trigger: DownFromPress),
            (action: "walk", source: PadAxis(LeftX)),
            (action: "look", source: PadStick(Right)),
        ])"#,
    );
    let axis = |axis, value| RawInput::PadAxis { pad: 0, axis, value };
    let mut rig = Rig::new(map, &["main"]);
    rig.push(1, RawInput::GamepadAdded { pad: 0, kind: GamepadType::XboxOne });
    rig.push(2, axis(PadAxis::RightTrigger, 0.9));
    rig.push(3, axis(PadAxis::LeftX, 0.8));
    rig.push(4, axis(PadAxis::RightX, 0.7));
    assert!(rig.update(10).contains(&ev("fire", Triggered, 2)));

    rig.focus_lost(20);
    rig.update(30);
    assert_eq!(rig.value("fire"), Vec2::ZERO);
    assert_eq!(rig.value("walk"), Vec2::ZERO, "held or not, nothing reads through a loss");

    // Back, and each axis jitters at last. Levels read as soon as they know.
    rig.push(40, axis(PadAxis::RightTrigger, 0.89));
    rig.push(41, axis(PadAxis::LeftX, 0.81));
    rig.push(42, axis(PadAxis::RightX, 0.71));
    assert_eq!(rig.update_for(50, "fire"), [], "the same hold");
    assert_eq!(rig.value("walk"), Vec2::new(0.81, 0.0));
    assert_eq!(rig.value("look"), Vec2::new(0.71, 0.0));

    rig.push(60, axis(PadAxis::RightTrigger, 0.9));
    assert_eq!(rig.update_for(70, "fire"), [], "and again");

    // Let go, nothing fires, and the next press is a press.
    rig.push(80, axis(PadAxis::RightTrigger, 0.0));
    assert_eq!(rig.update_for(90, "fire"), []);
    rig.push(100, axis(PadAxis::RightTrigger, 0.9));
    assert!(rig.update(110).contains(&ev("fire", Triggered, 100)));
    rig.push(120, axis(PadAxis::RightTrigger, 0.0));
    rig.update(130);

    // At rest as focus goes, a press after it counts, however suddenly it reads.
    rig.focus_lost(140);
    rig.update(150);
    rig.push(160, axis(PadAxis::RightTrigger, 0.9));
    assert!(rig.update(170).contains(&ev("fire", Triggered, 160)));

    // Eased off past the threshold before its first report: that's let go, so a press follows.
    rig.focus_lost(180);
    rig.update(190);
    rig.push(200, axis(PadAxis::RightTrigger, 0.2));
    assert_eq!(rig.update_for(210, "fire"), []);
    rig.push(220, axis(PadAxis::RightTrigger, 0.9));
    assert!(rig.update(230).contains(&ev("fire", Triggered, 220)));

    // Two losses with no report between them are still one hold.
    rig.focus_lost(240);
    rig.update(250);
    rig.focus_lost(260);
    rig.update(270);
    rig.push(280, axis(PadAxis::RightTrigger, 0.9));
    assert_eq!(rig.update_for(290, "fire"), []);

    // A pad that went and came back has nothing held.
    rig.focus_lost(300);
    rig.push(310, RawInput::GamepadRemoved { pad: 0 });
    rig.push(320, RawInput::GamepadAdded { pad: 0, kind: GamepadType::XboxOne });
    rig.update(330);
    rig.push(340, axis(PadAxis::RightTrigger, 0.9));
    assert!(rig.update(350).contains(&ev("fire", Triggered, 340)));
}

/// A stick reads two axes and a trigger any pad's, and each axis comes back with its own report. One that
/// was barely off rest coming back first doesn't say the held one let go.
#[test]
fn an_idle_axis_coming_back_first_does_not_end_a_hold_through_a_loss() {
    let map = map(
        r#"(name: "flick", kind: Button), (name: "fire", kind: Button)"#,
        r#"(name: "main", bindings: [
            (action: "flick", source: PadStick(Left), trigger: Pressed),
            (action: "fire", source: PadAxis(RightTrigger), trigger: DownFromPress),
        ])"#,
    );
    let axis = |pad, axis, value| RawInput::PadAxis { pad, axis, value };
    let mut rig = Rig::new(map, &["main"]);
    rig.push(1, RawInput::GamepadAdded { pad: 0, kind: GamepadType::XboxOne });
    rig.push(1, RawInput::GamepadAdded { pad: 1, kind: GamepadType::XboxOne });
    rig.push(2, axis(0, PadAxis::LeftY, 0.01));
    rig.push(3, axis(0, PadAxis::LeftX, 0.9));
    rig.push(4, axis(0, PadAxis::RightTrigger, 0.01));
    rig.push(5, axis(1, PadAxis::RightTrigger, 0.9));
    let fired = rig.update(10);
    assert!(fired.contains(&ev("flick", Triggered, 3)) && fired.contains(&ev("fire", Triggered, 5)));

    rig.focus_lost(20);
    rig.update(30);
    rig.push(40, axis(0, PadAxis::LeftY, 0.02));
    rig.push(41, axis(0, PadAxis::LeftX, 0.89));
    rig.push(42, axis(0, PadAxis::RightTrigger, 0.02));
    rig.push(43, axis(1, PadAxis::RightTrigger, 0.89));
    assert_eq!(rig.update(50), [], "the same holds");

    // Let go, the next presses count.
    rig.push(60, axis(0, PadAxis::LeftX, 0.0));
    rig.push(61, axis(1, PadAxis::RightTrigger, 0.0));
    assert_eq!(rig.update(70), []);
    rig.push(80, axis(0, PadAxis::LeftX, 0.9));
    rig.push(81, axis(1, PadAxis::RightTrigger, 0.9));
    let fired = rig.update(90);
    assert!(fired.contains(&ev("flick", Triggered, 80)) && fired.contains(&ev("fire", Triggered, 81)));

    // Released while focus was away, as the first reports say.
    rig.focus_lost(100);
    rig.update(110);
    rig.push(120, axis(0, PadAxis::LeftX, 0.0));
    rig.push(121, axis(1, PadAxis::RightTrigger, 0.0));
    rig.push(130, axis(0, PadAxis::LeftX, 0.9));
    rig.push(131, axis(1, PadAxis::RightTrigger, 0.9));
    let fired = rig.update(140);
    assert!(fired.contains(&ev("flick", Triggered, 130)) && fired.contains(&ev("fire", Triggered, 131)));

    // The axis that held it is back at rest, so the other's first report is a push the other way.
    rig.push(150, axis(0, PadAxis::LeftY, 0.01));
    rig.update(155);
    rig.focus_lost(160);
    rig.update(170);
    rig.push(180, axis(0, PadAxis::LeftX, 0.0));
    rig.update(185);
    rig.push(190, axis(0, PadAxis::LeftY, 0.9));
    assert!(rig.update(200).contains(&ev("flick", Triggered, 190)));
}

/// Leaving a menu, or a remap, starts bindings afresh, and one ignores what's held as it starts. A trigger
/// held through a loss reads zero until it reports, but it's held all the same.
#[test]
fn a_binding_starting_after_a_loss_knows_what_is_still_held() {
    let new_rig = || {
        let map = map(
            r#"(name: "fire", kind: Button), (name: "ok", kind: Button)"#,
            r#"(name: "fight", bindings: [
                (action: "fire", source: PadAxis(RightTrigger), trigger: DownFromPress, name: "fire"),
                (action: "ok", source: Key(E), name: "ok"),
            ])"#,
        );
        let mut rig = Rig::new(map, &["fight"]);
        rig.push(1, RawInput::GamepadAdded { pad: 0, kind: GamepadType::XboxOne });
        rig
    };
    let trigger = |value| RawInput::PadAxis { pad: 0, axis: PadAxis::RightTrigger, value };
    // Focus goes with a menu up, with one opening after it, and before a remap.
    for case in 0..3 {
        let mut rig = new_rig();
        let fight = rig.input.map().context("fight").unwrap();
        rig.push(2, trigger(0.9));
        rig.update(5);
        if case == 0 {
            rig.input.disable_context(fight);
            rig.update(10);
        }
        rig.focus_lost(20);
        rig.update(30);
        match case {
            0 => rig.input.enable_context(fight, 0),
            1 => {
                rig.input.disable_context(fight);
                rig.update(35);
                rig.input.enable_context(fight, 0);
            }
            _ => {
                rig.input.rebind("ok", Source::Key(Key::F)).unwrap();
            }
        }
        rig.update(40);
        rig.push(50, trigger(0.89));
        assert_eq!(rig.update_for(60, "fire"), [], "case {case}: the same hold");
        rig.push(70, trigger(0.0));
        assert_eq!(rig.update_for(80, "fire"), [], "case {case}");
        rig.push(90, trigger(0.9));
        assert!(rig.update(100).contains(&ev("fire", Triggered, 90)), "case {case}: a new press");
    }

    // It let go while the binding was away, so what follows the next loss is a press.
    let mut rig = new_rig();
    let fight = rig.input.map().context("fight").unwrap();
    rig.push(2, trigger(0.9));
    rig.update(5);
    rig.focus_lost(10);
    rig.input.disable_context(fight);
    rig.update(15);
    rig.push(20, trigger(0.01));
    rig.update(25);
    rig.input.enable_context(fight, 0);
    rig.update(30);
    rig.focus_lost(40);
    rig.update(45);
    rig.push(50, trigger(0.9));
    assert!(rig.update(60).contains(&ev("fire", Triggered, 50)));
}

/// A rebinding UI's capture is a choice, so a trigger still down from before the loss isn't one.
#[test]
fn an_axis_held_through_a_loss_is_not_captured() {
    let map = map(r#"(name: "fire", kind: Button)"#, r#"(name: "main", bindings: [])"#);
    let axis = |value| RawInput::PadAxis { pad: 0, axis: PadAxis::RightTrigger, value };
    let mut rig = Rig::new(map, &["main"]);
    rig.push(1, RawInput::GamepadAdded { pad: 0, kind: GamepadType::XboxOne });
    rig.push(2, axis(0.9));
    rig.update(10);
    rig.focus_lost(20);
    rig.update(30);
    rig.input.capture_next(CaptureFrom::Anything);
    rig.push(40, axis(0.89));
    rig.push(41, axis(0.87));
    rig.push(42, axis(0.48));
    rig.push(43, axis(0.52));
    rig.update(50);
    assert_eq!(rig.input.take_captured(), None);
    rig.push(60, axis(0.0));
    rig.push(70, axis(0.9));
    rig.update(80);
    assert_eq!(rig.input.take_captured(), Some(Source::PadAxis(PadAxis::RightTrigger)));
}

#[test]
fn losing_focus_releases_everything_without_firing_releases() {
    let map = map(
        r#"(name: "fire", kind: Button), (name: "walk", kind: Button)"#,
        r#"(name: "main", bindings: [
            (action: "fire", source: Key(F), trigger: Released),
            (action: "walk", source: Key(W)),
        ])"#,
    );
    let mut rig = Rig::new(map, &["main"]);
    rig.key(10, Scancode::F, true);
    rig.key(11, Scancode::W, true);
    rig.update(20);
    rig.input
        .handle_event(&Event::Lifecycle { timestamp: ms(25), event: LifecycleEvent::WillEnterBackground });
    assert_eq!(rig.update(30), [ev("fire", Canceled, 25), ev("walk", Completed, 25)]);
    // The real releases arriving later change nothing.
    rig.key(40, Scancode::F, false);
    assert_eq!(rig.update(50), []);
}

/// One binding per trigger that a release would fire or start, and one that reads the level.
fn release_triggers_map() -> InputMap {
    map(
        r#"(name: "fire", kind: Button), (name: "light", kind: Button), (name: "dash", kind: Button),
           (name: "walk", kind: Button)"#,
        r#"(name: "main", bindings: [
            (action: "fire", source: Key(F), trigger: Released),
            (action: "light", source: Key(L), trigger: Tap(seconds: 0.2)),
            (action: "dash", source: Key(D), trigger: DoubleTap(seconds: 0.3)),
            (action: "walk", source: Key(W)),
        ])"#,
    )
}

#[test]
fn losing_focus_in_sdls_order_fires_no_release() {
    // Review WA-1: SDL lets go of every held key with ordinary key-ups just before it reports the
    // loss, so the ups must not count as the player releasing: an alt-tab fired charged and light
    // attacks. Through `handle_event`, as the app sees it.
    let mut rig = Rig::new(release_triggers_map(), &["main"]);
    let held = [Scancode::D, Scancode::F, Scancode::L, Scancode::W];
    for (at, &scancode) in held.iter().enumerate() {
        rig.platform_key(10 + at as u64, scancode, true);
    }
    rig.update(20);
    rig.focus_lost_with_keys_held(25, &held);
    assert_eq!(
        rig.update(30),
        [
            ev("fire", Canceled, 25),
            ev("light", Canceled, 25),
            ev("dash", Canceled, 25),
            ev("walk", Completed, 25),
        ]
    );
    for action in ["fire", "light", "dash"] {
        assert!(!rig.fired(action), "{action}");
    }

    // The double tap didn't arm either: a press after the return starts a new one.
    rig.platform_key(40, Scancode::D, true);
    assert_eq!(rig.update(50), [ev("dash", Started, 40)]);
    assert!(!rig.fired("dash"));

    // Bindings work as ever after the return.
    rig.platform_key(60, Scancode::F, true);
    rig.platform_key(61, Scancode::F, false);
    rig.platform_key(62, Scancode::L, true);
    rig.platform_key(63, Scancode::L, false);
    rig.update(70);
    assert!(rig.fired("fire") && rig.fired("light"));
}

#[test]
fn going_to_the_background_in_sdls_order_fires_no_release() {
    // `SDL_OnApplicationWillEnterBackground` clears the keyboard focus too, so the same ups and
    // the loss come first, and the lifecycle event after them.
    let mut rig = Rig::new(release_triggers_map(), &["main"]);
    rig.platform_key(10, Scancode::F, true);
    rig.platform_key(11, Scancode::L, true);
    rig.update(20);
    rig.focus_lost_with_keys_held(25, &[Scancode::F, Scancode::L]);
    rig.background(25);
    assert_eq!(rig.update(30), [ev("fire", Canceled, 25), ev("light", Canceled, 25)]);
}

#[test]
fn a_mouse_button_up_just_before_the_loss_fires_nothing() {
    // SDL 3.4.18 posts no mouse-up for focus (`SDL_ResetMouse` is compiled out), so usually the
    // loss comes alone and a later release finds nothing held. Wayland's pointer leave does raise
    // held buttons, and the compositor may send it just before the keyboard's leave.
    let map = map(
        r#"(name: "aim", kind: Button), (name: "flick", kind: Button), (name: "walk", kind: Button)"#,
        r#"(name: "main", bindings: [
            (action: "aim", source: Mouse(Left), trigger: Released),
            (action: "flick", source: Mouse(Left), trigger: Tap(seconds: 0.2)),
            (action: "walk", source: Key(W)),
        ])"#,
    );
    let mut rig = Rig::new(map.clone(), &["main"]);
    rig.platform_left(10, true);
    rig.platform_key(11, Scancode::W, true);
    rig.update(20);
    rig.platform_left(25, false);
    rig.focus_lost_with_keys_held(25, &[Scancode::W]);
    assert_eq!(
        rig.update(30),
        [ev("aim", Canceled, 25), ev("flick", Canceled, 25), ev("walk", Completed, 25)]
    );
    assert!(!rig.fired("aim") && !rig.fired("flick"));

    // The usual order: the loss alone, and the real release much later.
    let mut rig = Rig::new(map, &["main"]);
    rig.platform_left(10, true);
    rig.update(20);
    rig.focus_lost(25);
    assert_eq!(rig.update(30), [ev("aim", Canceled, 25), ev("flick", Canceled, 25)]);
    rig.platform_left(40, false);
    assert_eq!(rig.update(50), []);
}

#[test]
fn only_the_releases_right_before_the_loss_count_as_part_of_it() {
    // A release with other input after it is the player's.
    let mut rig = Rig::new(release_triggers_map(), &["main"]);
    rig.platform_key(10, Scancode::F, true);
    rig.platform_key(11, Scancode::L, true);
    rig.platform_key(12, Scancode::W, true);
    rig.update(20);
    rig.platform_key(21, Scancode::F, false);
    rig.platform_key(22, Scancode::H, true);
    rig.focus_lost_with_keys_held(25, &[Scancode::H, Scancode::L, Scancode::W]);
    assert_eq!(
        rig.update(30),
        [
            ev("fire", Triggered, 21),
            ev("fire", Completed, 21),
            ev("light", Canceled, 25),
            ev("walk", Completed, 25),
        ]
    );

    // Raw input replays exactly as it was pushed: only `handle_event` knows SDL's order.
    let mut rig = Rig::new(release_triggers_map(), &["main"]);
    rig.key(10, Scancode::F, true);
    rig.update(20);
    rig.key(25, Scancode::F, false);
    rig.push(25, RawInput::ReleaseAll);
    assert_eq!(rig.update(30), [ev("fire", Triggered, 25), ev("fire", Completed, 25)]);
}

#[test]
fn a_removed_gamepad_lets_go_of_its_buttons() {
    let map = map(
        r#"(name: "guard", kind: Button)"#,
        r#"(name: "main", bindings: [(action: "guard", source: Pad(LeftShoulder))])"#,
    );
    let mut rig = Rig::new(map, &["main"]);
    rig.push(1, RawInput::GamepadAdded { pad: 0, kind: GamepadType::SwitchPro });
    rig.push(2, RawInput::PadButton { pad: 0, button: PadButton::LeftShoulder, down: true });
    assert_eq!(rig.update(10), [ev("guard", Started, 2), ev("guard", Triggered, 2)]);
    rig.push(12, RawInput::GamepadRemoved { pad: 0 });
    assert_eq!(rig.update(20), [ev("guard", Completed, 12)]);
    assert_eq!(rig.input.gamepads(), 0);
}

#[test]
fn losing_focus_frees_the_slots_of_fingers_whose_releases_never_come() {
    // Review FI-001: a finger down when focus or the foreground goes may never be released.
    // Its id must not keep a slot, or new fingers run out of them.
    let map = map(
        r#"(name: "press", kind: Button)"#,
        r#"(name: "main", bindings: [(action: "press", source: Touch(Press), trigger: Pressed)])"#,
    );
    let mut rig = Rig::new(map, &["main"]);
    rig.input.set_window_size(1000.0, 500.0);
    let pressed = |t| [ev("press", Started, t), ev("press", Triggered, t), ev("press", Completed, t)];
    for round in 0..2 * MAX_FINGERS as u64 {
        let t = 100 * (round + 1);
        rig.platform_touch(t, round, TouchPhase::Down);
        if round % 2 == 0 {
            rig.background(t + 10);
        } else {
            rig.focus_lost(t + 10);
        }
        assert_eq!(rig.update_for(t + 20, "press"), pressed(t), "finger {round}");
    }
    // Releasing everything through the system does the same.
    for round in 0..2 * MAX_FINGERS as u64 {
        let t = 10_000 + 100 * round;
        rig.platform_touch(t, 1000 + round, TouchPhase::Down);
        rig.input.release_all(ms(t + 10));
        assert_eq!(rig.update_for(t + 20, "press"), pressed(t), "finger {}", 1000 + round);
    }
}

#[test]
fn fingers_after_a_focus_loss_in_the_same_frame_keep_their_slots() {
    // Review FI-001, within one frame: slots are freed as the loss is translated, before the
    // fingers after it land, and those keep their slots until they lift, in a later frame too.
    let map = map(
        r#"(name: "tap", kind: Button)"#,
        r#"(name: "main", bindings: [(action: "tap", source: Touch(Press), trigger: Tap(seconds: 0.2))])"#,
    );
    let mut rig = Rig::new(map, &["main"]);
    rig.input.set_window_size(1000.0, 500.0);
    let mut expected = Vec::new();
    for round in 0..2 * MAX_FINGERS as u64 {
        rig.platform_touch(10 + 2 * round, round, TouchPhase::Down);
        rig.focus_lost(11 + 2 * round);
        expected.extend([ev("tap", Started, 10 + 2 * round), ev("tap", Canceled, 11 + 2 * round)]);
    }
    rig.platform_touch(60, 500, TouchPhase::Down);
    expected.push(ev("tap", Started, 60));
    assert_eq!(rig.update(70), expected);
    rig.platform_touch(80, 500, TouchPhase::Up);
    assert_eq!(rig.update(90), [ev("tap", Triggered, 80), ev("tap", Completed, 80)]);
    // The interrupted fingers' late releases find no finger and change nothing.
    for round in 0..2 * MAX_FINGERS as u64 {
        rig.platform_touch(100, round, TouchPhase::Up);
    }
    assert_eq!(rig.update(110), []);
    rig.platform_touch(120, 600, TouchPhase::Down);
    rig.platform_touch(130, 600, TouchPhase::Up);
    assert_eq!(
        rig.update(140),
        [ev("tap", Started, 120), ev("tap", Triggered, 130), ev("tap", Completed, 130)]
    );
}

#[test]
fn losing_focus_cancels_double_taps_waiting_for_their_second_press() {
    // Review FI-003: a double tap armed by its first tap is a sequence in progress. Losing focus
    // or the foreground cancels it at once, so the first press after resuming starts a new one.
    let map = map(
        r#"(name: "slow", kind: Button), (name: "dash", kind: Button)"#,
        r#"(name: "main", bindings: [
            (action: "slow", source: Touch(Press), trigger: DoubleTap(seconds: 0.3)),
            (action: "dash", source: Key(K), trigger: DoubleTap(seconds: 0.3)),
        ])"#,
    );
    let mut rig = Rig::new(map, &["main"]);
    rig.touch(10, 0, TouchPhase::Down, 50.0, 50.0);
    rig.touch(20, 0, TouchPhase::Up, 50.0, 50.0);
    rig.key(21, Scancode::K, true);
    rig.key(22, Scancode::K, false);
    assert_eq!(rig.update(30), [ev("slow", Started, 10), ev("dash", Started, 21)]);
    rig.background(40);
    assert_eq!(
        rig.update(50),
        [ev("slow", Canceled, 40), ev("dash", Canceled, 40)],
        "canceled when focus goes, not when the window closes"
    );

    rig.touch(60, 0, TouchPhase::Down, 50.0, 50.0);
    rig.key(61, Scancode::K, true);
    assert_eq!(rig.update(70), [ev("slow", Started, 60), ev("dash", Started, 61)], "new sequences");
    // Two genuine taps after resuming still fire, once each.
    rig.touch(80, 0, TouchPhase::Up, 50.0, 50.0);
    rig.key(81, Scancode::K, false);
    rig.touch(120, 0, TouchPhase::Down, 50.0, 50.0);
    rig.key(121, Scancode::K, true);
    assert_eq!(
        rig.update(130),
        [
            ev("slow", Triggered, 120),
            ev("slow", Completed, 120),
            ev("dash", Triggered, 121),
            ev("dash", Completed, 121),
        ]
    );
}

#[test]
fn a_double_tap_across_a_focus_loss_in_one_frame_does_not_fire() {
    // Review FI-003 within one frame, through the system's own release.
    let map = map(
        r#"(name: "slow", kind: Button)"#,
        r#"(name: "main", bindings: [(action: "slow", source: Touch(Press), trigger: DoubleTap(seconds: 0.3))])"#,
    );
    let mut rig = Rig::new(map, &["main"]);
    rig.touch(10, 0, TouchPhase::Down, 50.0, 50.0);
    rig.touch(20, 0, TouchPhase::Up, 50.0, 50.0);
    rig.input.release_all(ms(30));
    rig.touch(40, 0, TouchPhase::Down, 50.0, 50.0);
    rig.touch(50, 0, TouchPhase::Up, 50.0, 50.0);
    assert_eq!(rig.update(60), [ev("slow", Started, 10), ev("slow", Canceled, 30), ev("slow", Started, 40)]);
    // The tap after the release armed a double tap of its own.
    rig.touch(100, 0, TouchPhase::Down, 50.0, 50.0);
    assert_eq!(rig.update(110), [ev("slow", Triggered, 100), ev("slow", Completed, 100)]);
}

#[test]
fn a_removed_gamepad_leaves_other_devices_sequences_alone() {
    // Review FI-003's policy: only losing focus or the foreground cancels every sequence. A pad
    // that disconnects lets go of what it held, and a keyboard double tap stays armed.
    let map = map(
        r#"(name: "dash", kind: Button), (name: "guard", kind: Button)"#,
        r#"(name: "main", bindings: [
            (action: "dash", source: Key(K), trigger: DoubleTap(seconds: 0.3)),
            (action: "guard", source: Pad(LeftShoulder)),
        ])"#,
    );
    let mut rig = Rig::new(map, &["main"]);
    rig.push(1, RawInput::GamepadAdded { pad: 0, kind: GamepadType::XboxOne });
    rig.push(2, RawInput::PadButton { pad: 0, button: PadButton::LeftShoulder, down: true });
    rig.key(10, Scancode::K, true);
    rig.key(20, Scancode::K, false);
    assert_eq!(rig.update(30), [ev("guard", Started, 2), ev("guard", Triggered, 2), ev("dash", Started, 10)]);
    rig.push(40, RawInput::GamepadRemoved { pad: 0 });
    assert_eq!(rig.update(50), [ev("guard", Completed, 40)]);
    rig.key(60, Scancode::K, true);
    assert_eq!(rig.update(70), [ev("dash", Triggered, 60), ev("dash", Completed, 60)]);
}

/// `look` reads mouse motion while `grab` (the left button) is held, and finger drags always.
/// `pan` reads mouse motion too, but `grab`'s chord blocks it while held.
fn drag_map() -> InputMap {
    map(
        r#"(name: "grab", kind: Button), (name: "look", kind: Axis2D), (name: "pan", kind: Axis2D)"#,
        r#"(name: "main", bindings: [
            (action: "grab", source: Mouse(Left)),
            (action: "look", source: MouseMotion, chord: "grab"),
            (action: "look", source: Touch(Drag)),
            (action: "pan", source: MouseMotion),
        ])"#,
    )
}

#[test]
fn a_chorded_drag_takes_only_the_motion_after_its_press() {
    // Review FI-002: motion counts toward a chorded binding only while the chord is held.
    let mut rig = Rig::new(drag_map(), &["main"]);
    rig.mouse(1, 100.0);
    rig.left(2, true);
    rig.mouse(3, 1.0);
    assert_eq!(
        rig.update_for(16, "look"),
        [ev("look", Started, 3), ev("look", Triggered, 3)],
        "the drag starts with its first motion"
    );
    assert_eq!(rig.value("look"), Vec2::new(1.0, 0.0), "the motion before the press isn't a drag");
    assert_eq!(rig.value("pan"), Vec2::new(100.0, 0.0), "it pans, until the chord blocks panning");
}

#[test]
fn a_chorded_drag_keeps_the_motion_before_its_release() {
    // Review FI-002: motion taken while the chord was held is delivered, even when the chord
    // lets go later in the same update. The action stays triggered for that update.
    let mut rig = Rig::new(drag_map(), &["main"]);
    rig.left(2, true);
    rig.mouse(3, 1.0);
    rig.left(4, false);
    rig.mouse(5, 10.0);
    assert_eq!(rig.update_for(16, "look"), [ev("look", Started, 3), ev("look", Triggered, 3)]);
    assert_eq!(rig.value("look"), Vec2::new(1.0, 0.0), "the motion while held");
    assert!(rig.input.state(rig.action("look")).is_triggered());
    assert_eq!(rig.value("pan"), Vec2::new(10.0, 0.0), "the motion after the release pans");
    assert_eq!(rig.update_for(32, "look"), [ev("look", Completed, 32)]);
}

#[test]
fn motion_adds_up_the_same_however_updates_split_it() {
    // Review FI-002: every motion counts toward the chord's state when it arrived, so the
    // per-update values add up to the same totals wherever the frame boundaries fall.
    let mouse = |x: f32| RawInput::MouseMotion { delta: Vec2::new(x, 0.0) };
    let left = |down| RawInput::MouseButton { button: MouseButton::Left, down };
    let finger = |phase, x| RawInput::Touch { finger: 0, phase, position: Vec2::new(x, 100.0) };
    let inputs = [
        (10, mouse(5.0)),
        (20, left(true)),
        (30, mouse(1.0)),
        (40, finger(TouchPhase::Down, 100.0)),
        (50, mouse(2.0)),
        (60, finger(TouchPhase::Moved, 110.0)),
        (70, mouse(3.0)),
        (80, left(false)),
        (90, mouse(7.0)),
        (100, finger(TouchPhase::Moved, 130.0)),
        (110, left(true)),
        (120, mouse(20.0)),
        (130, finger(TouchPhase::Up, 130.0)),
        (140, left(false)),
    ];
    let splits: [Vec<u64>; 4] =
        [vec![], vec![75], vec![25, 55, 85, 115], (1..15).map(|n| 10 * n + 5).collect()];
    for split in splits {
        let mut rig = Rig::new(drag_map(), &["main"]);
        let (mut look, mut pan) = (Vec2::ZERO, Vec2::ZERO);
        let mut next = 0;
        for end in split.iter().copied().chain([200, 216]) {
            while let Some(&(t, input)) = inputs.get(next).filter(|(t, _)| *t < end) {
                rig.push(t, input);
                next += 1;
            }
            rig.input.update(ms(end));
            look += rig.value("look");
            pan += rig.value("pan");
        }
        // Held: 1 + 2 + 3 and 20 of mouse motion, plus 10 + 20 of finger drag. Not held: 5 + 7.
        assert_eq!((look, pan), (Vec2::new(56.0, 0.0), Vec2::new(12.0, 0.0)), "updates ending at {split:?}");
    }
}

#[test]
fn losing_focus_judges_motion_bindings_on_what_they_took() {
    // Review FI-002 with FI-003: losing focus judges motion bindings too. A drag keeps the
    // motion it took before the loss, and a binding that has taken none yet this update goes
    // idle, so a wheel notch after the loss starts a new run.
    let map = map(
        r#"(name: "grab", kind: Button), (name: "look", kind: Axis2D), (name: "next", kind: Button)"#,
        r#"(name: "main", bindings: [
            (action: "grab", source: Mouse(Left)),
            (action: "look", source: MouseMotion, chord: "grab"),
            (action: "next", source: MouseWheel, trigger: Pressed),
        ])"#,
    );
    let mut rig = Rig::new(map, &["main"]);
    rig.left(1, true);
    rig.mouse(2, 3.0);
    rig.wheel(3);
    rig.update(16);
    assert_eq!(rig.input.state(rig.action("next")).fire_count(), 1);

    rig.mouse(18, 4.0);
    rig.focus_lost(20);
    rig.mouse(22, 50.0);
    rig.wheel(30);
    assert_eq!(
        rig.update(32),
        [
            ev("grab", Completed, 20),
            ev("next", Started, 30),
            ev("next", Triggered, 30),
            ev("next", Completed, 30)
        ]
    );
    assert_eq!(rig.value("look"), Vec2::new(4.0, 0.0), "the drag keeps the motion it took before the loss");
    assert_eq!(rig.update_for(48, "look"), [ev("look", Completed, 48)]);
}

#[test]
fn losing_focus_fires_no_release_from_motion() {
    // Review WA-4: the motion before the loss still reads actuated in the loss's own evaluation,
    // so it used to fall in the next update, as a release. The loss ends the run instead.
    let triggers = [
        ("Released", true),
        ("Tap(seconds: 0.2)", true),
        ("DoubleTap(seconds: 0.2)", true),
        ("Hold(seconds: 0.2)", true),
        ("Pressed", false),
    ];
    type Moved = fn(&mut Rig, u64);
    let sources: [(&str, Moved); 2] =
        [("MouseMotion", |rig, t| rig.mouse(t, 3.0)), ("MouseWheel", |rig, t| rig.wheel(t))];
    for (source, moved) in sources {
        for (trigger, waits) in triggers {
            let bindings = format!(
                r#"(name: "main", bindings: [(action: "flick", source: {source}, trigger: {trigger})])"#
            );
            let mut rig = Rig::new(map(r#"(name: "flick", kind: Button)"#, &bindings), &["main"]);
            let case = format!("{trigger} on {source}");
            moved(&mut rig, 20);
            rig.focus_lost(30);
            let expected = if waits {
                vec![ev("flick", Started, 20), ev("flick", Canceled, 30)]
            } else {
                vec![ev("flick", Started, 20), ev("flick", Triggered, 20), ev("flick", Completed, 20)]
            };
            assert_eq!(rig.update(40), expected, "{case}: the update of the loss");
            assert_eq!(rig.update(50), [], "{case}: the update after");
            assert_eq!(rig.update(60), [], "{case}: and later");
            assert_eq!(rig.input.state(rig.action("flick")).phase(), sapphire_input::ActionPhase::Idle);
        }
    }

    // A later run is a run like any other.
    let bindings = r#"(name: "main", bindings: [(action: "flick", source: MouseMotion, trigger: Released)])"#;
    let mut rig = Rig::new(map(r#"(name: "flick", kind: Button)"#, bindings), &["main"]);
    rig.mouse(20, 3.0);
    rig.focus_lost(30);
    rig.update(40);
    rig.update(50);
    rig.mouse(60, 3.0);
    assert_eq!(rig.update(70), [ev("flick", Started, 60)]);
    assert_eq!(rig.update(80), [ev("flick", Triggered, 80), ev("flick", Completed, 80)]);
}

#[test]
fn motion_after_the_loss_in_its_update_stays_part_of_the_lost_run() {
    // Nothing fires for it, and the run has to end before the next can begin.
    let bindings = r#"(name: "main", bindings: [
        (action: "flick", source: MouseMotion, trigger: Released),
        (action: "next", source: MouseMotion, trigger: Pressed),
    ])"#;
    let actions = r#"(name: "flick", kind: Button), (name: "next", kind: Button)"#;
    let mut rig = Rig::new(map(actions, bindings), &["main"]);
    let fired = |rig: &Rig, action: &str| rig.input.state(rig.action(action)).fire_count();
    rig.mouse(20, 3.0);
    rig.focus_lost(30);
    rig.mouse(35, 3.0);
    rig.update(40);
    assert_eq!(fired(&rig, "next"), 1, "only as the run before the loss began");
    rig.mouse(45, 3.0);
    assert_eq!(rig.update(50), [], "still the same run");
    assert_eq!(rig.update(60), [], "it ends without a release");
    rig.mouse(65, 3.0);
    rig.update(70);
    assert_eq!(fired(&rig, "next"), 1, "a new run");
}

#[test]
fn losing_focus_fires_no_release_from_a_chorded_drag() {
    // The chord lets go in the loss's own evaluation, and the gate settles there as in any other
    // (review FI-002): the binding keeps what it took while held, without a release later.
    let map = map(
        r#"(name: "grab", kind: Button), (name: "flick", kind: Button), (name: "look", kind: Axis2D)"#,
        r#"(name: "main", bindings: [
            (action: "grab", source: Mouse(Left)),
            (action: "flick", source: MouseMotion, chord: "grab", trigger: Released),
            (action: "look", source: MouseMotion, chord: "grab"),
        ])"#,
    );
    let mut rig = Rig::new(map, &["main"]);
    rig.left(1, true);
    rig.mouse(2, 3.0);
    rig.focus_lost(4);
    rig.mouse(5, 50.0);
    assert_eq!(rig.update_for(16, "flick"), [ev("flick", Started, 2), ev("flick", Canceled, 4)]);
    assert_eq!(rig.value("look"), Vec2::new(3.0, 0.0), "the motion while held, and only that");
    assert_eq!(rig.update_for(32, "flick"), []);
}

/// A rig binding `flick` to `source` with `trigger`, in a window touches are measured against.
fn touch_rig(source: &str, trigger: &str) -> Rig {
    let bindings =
        format!(r#"(name: "main", bindings: [(action: "flick", source: {source}, trigger: {trigger})])"#);
    let mut rig = Rig::new(map(r#"(name: "flick", kind: Button)"#, &bindings), &["main"]);
    rig.input.set_window_size(1000.0, 500.0);
    rig
}

#[test]
fn a_canceled_touch_fires_no_release_from_its_motion() {
    // Review WA-5: system gestures cancel touches routinely on phones. The motion before the cancel
    // still read actuated, or fell in a later evaluation with no abort, so it fired as a release.
    // One finger drags and a second makes it a pinch; the OS takes them all back.
    let triggers = ["Released", "Tap(seconds: 0.2)", "DoubleTap(seconds: 0.2)", "Hold(seconds: 0.2)"];
    let sources: [(&str, &[u64]); 2] = [("Touch(Drag)", &[1]), ("Touch(Pinch)", &[1, 2])];
    for (source, fingers) in sources {
        for trigger in triggers {
            for same_update in [true, false] {
                let case = format!("{trigger} on {source}, same update: {same_update}");
                let mut rig = touch_rig(source, trigger);
                for (at, &id) in fingers.iter().enumerate() {
                    rig.platform_touch_at(10 + at as u64, id, TouchPhase::Down, 0.1 + 0.1 * at as f32);
                }
                let last = fingers[fingers.len() - 1];
                rig.platform_touch_at(20, last, TouchPhase::Moved, 0.6);
                let mut events = Vec::new();
                if !same_update {
                    events = rig.update(25);
                }
                for &id in fingers {
                    rig.platform_touch_at(30, id, TouchPhase::Canceled, 0.6);
                }
                events.extend(rig.update(40));
                events.extend(rig.update(50));
                events.extend(rig.update(60));
                assert_eq!(events, [ev("flick", Started, 20), ev("flick", Canceled, 30)], "{case}");
            }
        }
    }

    // The next touch's run is a run like any other.
    let mut rig = touch_rig("Touch(Drag)", "Released");
    rig.platform_touch_at(10, 1, TouchPhase::Down, 0.1);
    rig.platform_touch_at(20, 1, TouchPhase::Moved, 0.6);
    rig.platform_touch_at(30, 1, TouchPhase::Canceled, 0.6);
    rig.update(40);
    rig.update(50);
    rig.platform_touch_at(60, 2, TouchPhase::Down, 0.1);
    rig.platform_touch_at(70, 2, TouchPhase::Moved, 0.6);
    assert_eq!(rig.update(80), [ev("flick", Started, 70)]);
    assert_eq!(rig.update(90), [ev("flick", Triggered, 90), ev("flick", Completed, 90)]);

    // `Down` reads the level: what the finger moved stays delivered for that update.
    let mut rig = touch_rig("Touch(Drag)", "Down");
    rig.platform_touch_at(10, 1, TouchPhase::Down, 0.1);
    rig.platform_touch_at(20, 1, TouchPhase::Moved, 0.6);
    rig.platform_touch_at(30, 1, TouchPhase::Canceled, 0.6);
    assert_eq!(rig.update(40), [ev("flick", Started, 20), ev("flick", Triggered, 20)]);
    assert_eq!(rig.update(50), [ev("flick", Completed, 50)]);
}

#[test]
fn a_canceled_touch_leaves_other_devices_sequences_alone() {
    // Only touch's own motion ends with the cancel. A double tap armed by a key, a key held for its
    // release and the mouse's run of motion all carry on and fire.
    let map = map(
        r#"(name: "drag", kind: Button), (name: "flick", kind: Button), (name: "dash", kind: Button),
           (name: "fire", kind: Button)"#,
        r#"(name: "main", bindings: [
            (action: "drag", source: Touch(Drag), trigger: Released),
            (action: "flick", source: MouseMotion, trigger: Released),
            (action: "dash", source: Key(K), trigger: DoubleTap(seconds: 0.3)),
            (action: "fire", source: Key(F), trigger: Released),
        ])"#,
    );
    let mut rig = Rig::new(map, &["main"]);
    rig.input.set_window_size(1000.0, 500.0);
    rig.key(1, Scancode::K, true);
    rig.key(2, Scancode::K, false);
    rig.key(3, Scancode::F, true);
    rig.platform_touch_at(10, 1, TouchPhase::Down, 0.1);
    rig.platform_touch_at(20, 1, TouchPhase::Moved, 0.6);
    rig.mouse(21, 3.0);
    rig.platform_touch_at(30, 1, TouchPhase::Canceled, 0.6);
    assert_eq!(
        rig.update(40),
        [
            ev("dash", Started, 1),
            ev("fire", Started, 3),
            ev("drag", Started, 20),
            ev("flick", Started, 21),
            ev("drag", Canceled, 30),
        ]
    );
    assert_eq!(rig.update(50), [ev("flick", Triggered, 50), ev("flick", Completed, 50)], "its run ends");
    rig.key(60, Scancode::K, true);
    rig.key(61, Scancode::F, false);
    assert_eq!(
        rig.update(70),
        [
            ev("dash", Triggered, 60),
            ev("dash", Completed, 60),
            ev("fire", Triggered, 61),
            ev("fire", Completed, 61),
        ]
    );
}

#[test]
fn only_the_os_taking_a_finger_back_ends_touchs_motion() {
    // A finger lifting is the player letting go, past the tap slop and all.
    let mut rig = touch_rig("Touch(Drag)", "Released");
    rig.platform_touch_at(10, 1, TouchPhase::Down, 0.1);
    rig.platform_touch_at(20, 1, TouchPhase::Moved, 0.6);
    rig.platform_touch_at(30, 1, TouchPhase::Up, 0.6);
    assert_eq!(rig.update(40), [ev("flick", Started, 20)]);
    assert_eq!(rig.update(50), [ev("flick", Triggered, 50), ev("flick", Completed, 50)]);

    // A late cancel of a finger no longer down says nothing of the fingers that are, however it
    // arrives: one with no slot is dropped, and a raw one finds no finger.
    let mut rig = touch_rig("Touch(Drag)", "Released");
    rig.platform_touch_at(10, 1, TouchPhase::Down, 0.1);
    rig.platform_touch_at(20, 1, TouchPhase::Moved, 0.6);
    rig.platform_touch_at(21, 99, TouchPhase::Canceled, 0.6);
    rig.touch(22, 5, TouchPhase::Canceled, 0.0, 0.0);
    assert_eq!(rig.update(40), [ev("flick", Started, 20)]);
    assert_eq!(rig.update(50), [ev("flick", Triggered, 50), ev("flick", Completed, 50)]);
}

#[test]
fn a_motion_pulse_fires_once_however_many_inputs_follow_it() {
    // Review FI-006: evaluating the bindings for some other input must not replay a motion
    // binding's pulse.
    let map = map(
        r#"(name: "next", kind: Button)"#,
        r#"(name: "main", bindings: [(action: "next", source: MouseWheel, trigger: Pressed)])"#,
    );
    for others in [0, 1, 10] {
        let mut rig = Rig::new(map.clone(), &["main"]);
        rig.wheel(10);
        for n in 0..others {
            rig.key(11 + 2 * n, Scancode::H, true);
            rig.key(12 + 2 * n, Scancode::H, false);
        }
        assert_eq!(
            rig.update(100),
            [ev("next", Started, 10), ev("next", Triggered, 10), ev("next", Completed, 10)],
            "with {others} other inputs"
        );
        assert_eq!(rig.input.state(rig.action("next")).fire_count(), 1);
    }
}

#[test]
fn edge_triggers_on_motion_fire_once_per_run_of_updates_with_motion() {
    // Review FI-006: motion is an impulse. A binding is actuated in the updates that gave it
    // motion, so a pressed trigger fires as a run of such updates begins and a released one as
    // it ends, whatever other input arrives, and nothing fires again until the next run.
    let map = map(
        r#"(name: "next", kind: Button), (name: "settle", kind: Button)"#,
        r#"(name: "main", bindings: [
            (action: "next", source: MouseWheel, trigger: Pressed),
            (action: "settle", source: MouseWheel, trigger: Released),
        ])"#,
    );
    let mut rig = Rig::new(map, &["main"]);
    let fired = |rig: &Rig| {
        (rig.input.state(rig.action("next")).fire_count(), rig.input.state(rig.action("settle")).fire_count())
    };
    let other = |rig: &mut Rig, t| {
        rig.key(t, Scancode::H, true);
        rig.key(t + 1, Scancode::H, false);
    };
    rig.wheel(10);
    other(&mut rig, 11);
    rig.update(16);
    assert_eq!(fired(&rig), (1, 0), "a run begins");
    rig.wheel(20);
    other(&mut rig, 21);
    rig.update(32);
    assert_eq!(fired(&rig), (0, 0), "the same run");
    other(&mut rig, 40);
    assert_eq!(
        rig.update_for(48, "settle"),
        [ev("settle", Triggered, 48), ev("settle", Completed, 48)],
        "the run ends with the first update without motion"
    );
    other(&mut rig, 50);
    rig.update(64);
    assert_eq!(fired(&rig), (0, 0), "nothing replays the release");
    rig.wheel(70);
    rig.update(80);
    assert_eq!(fired(&rig), (1, 0), "a new run");
}

/// A 3× Android phone's window coordinates are pixels, and an iPhone's are points. A thumb that drifts
/// by 8 points is the same thumb on both: it's still a tap, it drags as far, and a swipe is as long.
#[test]
fn gestures_measure_points_whatever_a_window_coordinate_is() {
    let bindings = || {
        map(
            r#"(name: "tap", kind: Button), (name: "dodge", kind: Button), (name: "orbit", kind: Axis2D)"#,
            r#"(name: "main", bindings: [
                (action: "tap", source: Touch(Press), trigger: Tap(seconds: 0.3)),
                (action: "dodge", source: Touch(Swipe(Right)), trigger: Pressed),
                (action: "orbit", source: Touch(Drag)),
            ])"#,
        )
    };
    let tapped = |logged: &[Logged], t| logged.contains(&ev("tap", Triggered, t));
    // The same 800 × 360 points on both: an iPhone's, and a phone of 2400 × 1080 pixels.
    for (what, width, height, points) in
        [("iPhone", 800.0, 360.0, None), ("Android at 3×", 2400.0, 1080.0, Some(1.0 / 3.0))]
    {
        let mut phone = Rig::new(bindings(), &["main"]);
        phone.input.set_window_size(width, height);
        if let Some(points) = points {
            phone.input.set_points_per_coordinate(points);
        }
        // Across the window by shares, so both land on the same point.
        let x = |points: f32| 0.5 + points / 800.0;

        phone.platform_touch_at(10, 1, TouchPhase::Down, x(0.0));
        phone.platform_touch_at(20, 1, TouchPhase::Moved, x(8.0));
        let logged = phone.update(30);
        assert!((phone.value("orbit").x - 8.0).abs() < 1e-3, "{what}: {}", phone.value("orbit"));
        phone.platform_touch_at(40, 1, TouchPhase::Up, x(8.0));
        let logged = [logged, phone.update(50)].concat();
        assert!(tapped(&logged, 40), "{what}: 8 points is still a tap: {logged:?}");

        phone.platform_touch_at(100, 1, TouchPhase::Down, x(0.0));
        phone.platform_touch_at(110, 1, TouchPhase::Moved, x(20.0));
        phone.platform_touch_at(120, 1, TouchPhase::Up, x(20.0));
        let logged = phone.update(130);
        assert!(!tapped(&logged, 120), "{what}: 20 points is a drag: {logged:?}");

        phone.platform_touch_at(1000, 1, TouchPhase::Down, x(0.0));
        phone.platform_touch_at(1100, 1, TouchPhase::Up, x(50.0));
        let logged = phone.update(1110);
        assert!(!logged.contains(&ev("dodge", Triggered, 1100)), "{what}: 50 points is no swipe");
        phone.platform_touch_at(2000, 1, TouchPhase::Down, x(0.0));
        phone.platform_touch_at(2100, 1, TouchPhase::Up, x(70.0));
        let logged = phone.update(2110);
        assert!(logged.contains(&ev("dodge", Triggered, 2100)), "{what}: 70 points is: {logged:?}");
    }
}

#[test]
fn motion_timers_advance_at_their_deadline_without_replaying_pulses() {
    for source in ["MouseMotion", "MouseWheel", "MouseWheelHorizontal", "Touch(Drag)", "Touch(Pinch)"] {
        for (trigger, event) in [
            ("Hold(seconds: 0.2)", Triggered),
            ("Tap(seconds: 0.2)", Canceled),
            ("DoubleTap(seconds: 0.2)", Canceled),
        ] {
            let bindings = format!(
                r#"(name: "main", bindings: [
                (action: "timed", source: {source}, trigger: {trigger}),
                (action: "pulse", source: {source}, trigger: Pressed),
            ])"#
            );
            let mut rig = Rig::new(
                map(
                    r#"(name: "timed", kind: Button, consume: false), (name: "pulse", kind: Button, consume: false)"#,
                    &bindings,
                ),
                &["main"],
            );
            if source.starts_with("Touch") {
                rig.touch(1, 0, TouchPhase::Down, 0.0, 0.0);
                if source == "Touch(Pinch)" {
                    rig.touch(1, 1, TouchPhase::Down, 10.0, 0.0);
                }
            }
            for t in [2, 100, 190] {
                match source {
                    "MouseMotion" => rig.mouse(t, 1.0),
                    "MouseWheel" | "MouseWheelHorizontal" => {
                        rig.push(t, RawInput::MouseWheel { delta: Vec2::ONE })
                    }
                    "Touch(Drag)" => rig.touch(t, 0, TouchPhase::Moved, t as f32, 0.0),
                    _ => rig.touch(t, 1, TouchPhase::Moved, 10.0 + t as f32 * 20.0, 0.0),
                }
                rig.update(t + 1);
            }
            let events = rig.update(250);
            assert!(events.contains(&ev("timed", event, 202)), "{source}, {trigger}: {events:?}");
            assert!(
                !events.iter().any(|(name, kind, _)| name == "pulse" && *kind == Triggered),
                "no repeated pulse: {events:?}"
            );
        }
    }
}

#[test]
fn captured_axes_wait_for_rest_before_dispatching_any_trigger() {
    for trigger in ["Pressed", "Down", "Hold(seconds: 0.2)"] {
        let bindings = format!(
            r#"(name: "main", bindings: [(action: "fire", source: PadAxis(RightTrigger), trigger: {trigger})])"#
        );
        let mut rig = Rig::new(map(r#"(name: "fire", kind: Button)"#, &bindings), &["main"]);
        rig.push(1, RawInput::GamepadAdded { pad: 0, kind: GamepadType::XboxOne });
        rig.update(1);
        rig.input.capture_next(CaptureFrom::Anything);
        let axis = |value| RawInput::PadAxis { pad: 0, axis: PadAxis::RightTrigger, value };
        rig.push(2, axis(0.9));
        assert_eq!(rig.update(10), [], "{trigger}");
        assert_eq!(rig.input.take_captured(), Some(Source::PadAxis(PadAxis::RightTrigger)));
        assert_eq!(rig.update(250), [], "{trigger}: held capture");
        rig.push(260, axis(0.0));
        assert_eq!(rig.update(270), []);
        rig.push(280, axis(0.9));
        let events = rig.update(500);
        assert!(events.iter().any(|(_, kind, _)| *kind == Triggered), "{trigger}: {events:?}");
    }
}

/// A capture lasts until the source is at rest, under its dead zone, not until it reads under its binding's
/// threshold: a pull that captured at half travel, still going, mustn't then fire a binding that wants more.
#[test]
fn a_capture_lasts_until_rest_past_a_threshold_above_it() {
    let bindings = r#"(name: "main", bindings: [(action: "fire", source: PadAxis(RightTrigger), actuation: Some(0.8), modifiers: [DeadZone(lower: 0.15, upper: 0.95)])])"#;
    let mut rig = Rig::new(map(r#"(name: "fire", kind: Button)"#, bindings), &["main"]);
    rig.push(1, RawInput::GamepadAdded { pad: 0, kind: GamepadType::XboxOne });
    rig.update(1);
    rig.input.capture_next(CaptureFrom::Anything);
    let axis = |value| RawInput::PadAxis { pad: 0, axis: PadAxis::RightTrigger, value };
    rig.push(2, axis(0.5));
    assert_eq!(rig.update(10), []);
    assert_eq!(rig.input.take_captured(), Some(Source::PadAxis(PadAxis::RightTrigger)));
    rig.push(20, axis(0.9));
    rig.push(30, axis(1.0));
    assert_eq!(rig.update(40), [], "the same pull, on past the threshold");
    // Eased off into the dead zone is at rest, so the next pull is a press.
    rig.push(50, axis(0.1));
    assert_eq!(rig.update(60), []);
    rig.push(70, axis(0.9));
    let events = rig.update(80);
    assert!(events.iter().any(|(_, kind, _)| *kind == Triggered), "{events:?}");
}

/// A worn trigger rests a little above zero, and a binding with no dead zone never reads that as rest. Let go and
/// pulled again is a new press all the same, though the pull that captured isn't, however it wavers.
#[test]
fn a_captured_trigger_that_rests_above_zero_presses_on_its_next_pull() {
    for trigger in ["Pressed", "DownFromPress"] {
        let bindings = format!(
            r#"(name: "main", bindings: [(action: "fire", source: PadAxis(RightTrigger), trigger: {trigger})])"#
        );
        let mut rig = Rig::new(map(r#"(name: "fire", kind: Button)"#, &bindings), &["main"]);
        rig.push(1, RawInput::GamepadAdded { pad: 0, kind: GamepadType::XboxOne });
        let axis = |value| RawInput::PadAxis { pad: 0, axis: PadAxis::RightTrigger, value };
        rig.push(2, axis(0.02));
        rig.update(3);
        rig.input.capture_next(CaptureFrom::Anything);
        rig.push(4, axis(0.55));
        assert_eq!(rig.update(5), [], "{trigger}");
        assert_eq!(rig.input.take_captured(), Some(Source::PadAxis(PadAxis::RightTrigger)));
        for (at, value) in [(10, 0.9), (20, 0.47), (30, 1.0), (40, 0.02)] {
            rig.push(at, axis(value));
            assert_eq!(rig.update(at + 5), [], "{trigger}: the pull that captured, at {value}");
        }
        rig.push(50, axis(0.9));
        assert!(rig.update(55).contains(&ev("fire", Triggered, 50)), "{trigger}: the next pull");
    }
}

/// The pad that captured may rest above zero for good, once let go. Another pad's pull is a press all the same, but
/// not while the captured pull is still held.
#[test]
fn a_captured_pull_let_go_on_one_pad_leaves_the_others_theirs() {
    let bindings = r#"(name: "main", bindings: [(action: "fire", source: PadAxis(RightTrigger), trigger: DownFromPress)])"#;
    let mut rig = Rig::new(map(r#"(name: "fire", kind: Button)"#, bindings), &["main"]);
    let axis = |pad, value| RawInput::PadAxis { pad, axis: PadAxis::RightTrigger, value };
    for pad in [0, 1] {
        rig.push(1, RawInput::GamepadAdded { pad, kind: GamepadType::XboxOne });
    }
    rig.input.capture_next(CaptureFrom::Gamepad);
    rig.push(2, axis(0, 0.9));
    assert_eq!(rig.update(3), []);
    assert_eq!(rig.input.take_captured(), Some(Source::PadAxis(PadAxis::RightTrigger)));
    for (at, pad, value) in [(10, 1, 0.9), (20, 1, 0.0), (30, 0, 0.02)] {
        rig.push(at, axis(pad, value));
        assert_eq!(rig.update(at + 5), [], "pad {pad} at {value}, with the captured pull not yet let go");
    }
    rig.push(40, axis(1, 0.9));
    assert!(rig.update(45).contains(&ev("fire", Triggered, 40)), "the other pad's pull");
}

#[test]
fn a_lift_moves_under_the_press_gate_before_releasing_it() {
    for moved_first in [false, true] {
        for same_update in [false, true] {
            for x in [5.0, 10.0, 11.0] {
                let mut rig = Rig::new(
                    map(
                        r#"(name: "press", kind: Button), (name: "drag", kind: Axis2D)"#,
                        r#"(name: "main", bindings: [(action: "press", source: Touch(Press)), (action: "drag", source: Touch(Drag), chord: "press")])"#,
                    ),
                    &["main"],
                );
                rig.touch(1, 0, TouchPhase::Down, 0.0, 0.0);
                if !same_update {
                    rig.update(2);
                }
                if moved_first {
                    rig.touch(3, 0, TouchPhase::Moved, x, 0.0);
                }
                rig.touch(3, 0, TouchPhase::Up, x, 0.0);
                rig.update(4);
                assert_eq!(
                    rig.value("drag"),
                    Vec2::new(if x <= 10.0 { x } else { 0.0 }, 0.0),
                    "moved first {moved_first}, same update {same_update}"
                );
            }
        }
    }
}

#[test]
fn nonfinite_input_and_overflowing_binding_values_do_not_escape_as_actions() {
    let mut rig = Rig::new(
        map(
            r#"(name: "look", kind: Axis2D), (name: "scaled", kind: Axis2D), (name: "sum", kind: Axis2D), (name: "pulse", kind: Axis2D)"#,
            r#"(name: "main", bindings: [
            (action: "look", source: MouseMotion),
            (action: "scaled", source: Virtual("scale"), modifiers: [Scale((3.0e38, 1.0))]),
            (action: "sum", source: Virtual("one")), (action: "sum", source: Virtual("two")),
            (action: "pulse", source: Virtual("one")), (action: "pulse", source: Virtual("two"), trigger: Pressed),
        ])"#,
        ),
        &["main"],
    );
    for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        rig.mouse(1, value);
    }
    let control = |rig: &Rig, name| rig.input.map().virtual_control(name).expect("control");
    rig.input.inject(control(&rig, "scale"), Vec2::new(2.0, 0.0), ms(2));
    rig.input.inject(control(&rig, "one"), Vec2::new(f32::MAX, 0.0), ms(2));
    rig.input.inject(control(&rig, "two"), Vec2::new(f32::MAX, 0.0), ms(2));
    rig.update(3);
    assert_eq!(rig.value("look"), Vec2::ZERO);
    assert_eq!(rig.value("scaled"), Vec2::ZERO);
    assert_eq!(rig.value("sum"), Vec2::new(f32::MAX, 0.0));
    assert!(rig.input.events().iter().all(|event| event.value.is_finite()));
}

#[test]
fn os_touch_cancellation_does_not_require_a_finite_unused_position() {
    let mut rig = touch_rig("Touch(Press)", "Released");
    rig.touch(1, 0, TouchPhase::Down, 0.0, 0.0);
    rig.update(2);
    rig.touch(3, 0, TouchPhase::Canceled, f32::NAN, f32::INFINITY);
    assert_eq!(rig.update(4), [ev("flick", Canceled, 3)]);
    assert_eq!(rig.update(5), []);
}

#[test]
fn disconnect_cancels_the_platforms_synthetic_releases() {
    use sapphire_platform::{GamepadAxis, GamepadButton, GamepadEvent, GamepadId};
    for disconnect in [false, true] {
        let mut rig = Rig::new(
            map(
                r#"(name: "tap", kind: Button), (name: "release", kind: Button)"#,
                r#"(name: "main", bindings: [
                (action: "tap", source: Pad(South), trigger: Tap(seconds: 0.2)),
                (action: "release", source: PadAxis(RightTrigger), trigger: Released),
            ])"#,
            ),
            &["main"],
        );
        let gamepad = GamepadId::from_raw(7);
        let mut send =
            |at, event| rig.input.handle_event(&Event::Gamepad { gamepad, timestamp: ms(at), event });
        send(1, GamepadEvent::Added { kind: GamepadType::XboxOne });
        send(2, GamepadEvent::Button { button: GamepadButton::South, down: true });
        send(3, GamepadEvent::Axis { axis: GamepadAxis::RightTrigger, value: 1.0 });
        send(4, GamepadEvent::Button { button: GamepadButton::South, down: false });
        send(5, GamepadEvent::Axis { axis: GamepadAxis::RightTrigger, value: 0.0 });
        if disconnect {
            send(6, GamepadEvent::Removed);
        }
        let events = rig.update(10);
        assert_eq!(events.contains(&ev("tap", Triggered, 4)), !disconnect);
        assert_eq!(events.contains(&ev("release", Triggered, 5)), !disconnect);
    }
}

#[test]
fn a_captured_pad_changes_prompts_without_pressing_its_button() {
    use sapphire_platform::{GamepadButton, GamepadEvent, GamepadId};
    let mut rig = Rig::new(
        map(
            r#"(name: "confirm", kind: Button)"#,
            r#"(name: "main", bindings: [(action: "confirm", source: Pad(South))])"#,
        ),
        &["main"],
    );
    let gamepad = GamepadId::from_raw(17);
    rig.input.capture_next(CaptureFrom::Gamepad);
    for event in [
        GamepadEvent::Added { kind: GamepadType::PlayStation5 },
        GamepadEvent::Button { button: GamepadButton::South, down: true },
    ] {
        rig.input.handle_event(&Event::Gamepad { gamepad, timestamp: ms(1), event });
    }
    assert_eq!(rig.update(10), []);
    assert_eq!(rig.input.take_captured(), Some(Source::Pad(PadButton::South)));
    assert_eq!(rig.input.active_gamepad(), Some(gamepad));
    assert_eq!(rig.input.last_device(), Some(DeviceKind::Gamepad(GamepadFamily::PlayStation)));
}

#[test]
fn rebinding_the_last_toggle_releases_only_its_action() {
    let mut rig = Rig::new(
        map(
            r#"(name: "one", kind: Button), (name: "two", kind: Button)"#,
            r#"(name: "main", bindings: [
            (action: "one", source: Key(J), trigger: Toggle, name: "only"),
            (action: "two", source: Key(K), trigger: Toggle, name: "first"),
            (action: "two", source: Key(L), trigger: Toggle),
        ])"#,
        ),
        &["main"],
    );
    for scan in [Scancode::J, Scancode::K] {
        rig.key(1, scan, true);
        rig.key(2, scan, false);
    }
    rig.update(5);
    rig.input.rebind("only", Source::Key(Key::F)).unwrap();
    assert_eq!(rig.update(6), [ev("one", Completed, 5)]);
    rig.input.rebind("first", Source::Key(Key::G)).unwrap();
    assert_eq!(rig.update(7), []);
    assert!(rig.input.state(rig.action("two")).is_triggered());
    rig.key(8, Scancode::F, true);
    assert!(rig.update(9).contains(&ev("one", Triggered, 8)));
}

#[test]
fn two_rebinds_before_an_update_keep_an_untouched_toggle() {
    // A swap of two buttons is two rebinds with no update between them.
    let mut rig = Rig::new(
        map(
            r#"(name: "sprint", kind: Button), (name: "light", kind: Button), (name: "heavy", kind: Button)"#,
            r#"(name: "main", bindings: [
            (action: "sprint", source: Key(LeftShift), trigger: Toggle),
            (action: "light", source: Key(J), name: "light"),
            (action: "heavy", source: Key(K), name: "heavy"),
        ])"#,
        ),
        &["main"],
    );
    rig.key(1, Scancode::LEFT_SHIFT, true);
    rig.key(2, Scancode::LEFT_SHIFT, false);
    rig.update(5);
    assert!(rig.input.state(rig.action("sprint")).is_triggered());
    rig.input.rebind("light", Source::Key(Key::K)).unwrap();
    rig.input.rebind("heavy", Source::Key(Key::J)).unwrap();
    assert_eq!(rig.update(6), []);
    assert!(rig.input.state(rig.action("sprint")).is_triggered());
}

#[test]
fn a_reused_contact_cancels_the_old_hold_before_starting_its_tap() {
    use sapphire_input::PointerPhase::{Canceled as Cancel, Down, Up};
    let mut rig = Rig::new(
        map(
            r#"(name: "hold", kind: Button), (name: "tap", kind: Button)"#,
            r#"(name: "main", bindings: [
            (action: "hold", source: Touch(Press), trigger: Hold(seconds: 0.4)),
            (action: "tap", source: Touch(Press), trigger: Tap(seconds: 0.2)),
        ])"#,
        ),
        &["main"],
    );
    rig.touch(1, 0, TouchPhase::Down, 10.0, 10.0);
    rig.touch(390, 0, TouchPhase::Down, 200.0, 200.0);
    rig.touch(440, 0, TouchPhase::Up, 200.0, 200.0);
    let events = rig.update(450);
    assert_eq!(
        events.iter().filter(|(_, kind, _)| *kind == Triggered).collect::<Vec<_>>(),
        [&ev("tap", Triggered, 440)]
    );
    assert_eq!(rig.input.pointers().iter().map(|p| p.phase).collect::<Vec<_>>(), [Down, Cancel, Down, Up]);
}

#[test]
fn a_plain_tap_cannot_prime_a_chorded_double_tap() {
    let mut rig = Rig::new(
        map(
            r#"(name:"save",kind:Button), (name:"ctrl",kind:Button)"#,
            r#"(name:"main",bindings:[
            (action:"ctrl",source:Key(LeftCtrl)),
            (action:"save",source:Key(S),trigger:DoubleTap(seconds:0.3),chord:"ctrl"),
        ])"#,
        ),
        &["main"],
    );
    rig.key(10, Scancode::S, true);
    rig.key(20, Scancode::S, false);
    rig.update(30);
    rig.key(50, Scancode::LEFT_CTRL, true);
    rig.key(100, Scancode::S, true);
    rig.key(110, Scancode::S, false);
    assert!(!rig.update(120).iter().any(|(name, kind, _)| name == "save" && *kind == Triggered));
    rig.key(150, Scancode::S, true);
    rig.key(160, Scancode::S, false);
    assert!(rig.update(170).iter().any(|(name, kind, _)| name == "save" && *kind == Triggered));
}

#[test]
fn a_new_trigger_reader_waits_for_the_captured_pull_but_ignores_resting_drift() {
    for rebind in [false, true] {
        let mut rig = Rig::new(
            map(
                r#"(name:"fire",kind:Button)"#,
                r#"(name:"main",bindings:[(name:"trigger",action:"fire",source:PadAxis(RightTrigger),trigger:Pressed,
                actuation:Some(0.8),modifiers:[DeadZone(lower:0.15,upper:0.95)])])"#,
            ),
            if rebind { &["main"] } else { &[] },
        );
        let axis = |value| RawInput::PadAxis { pad: 0, axis: PadAxis::RightTrigger, value };
        rig.push(1, RawInput::GamepadAdded { pad: 0, kind: GamepadType::XboxOne });
        rig.update(1);
        if rebind {
            rig.input.rebind("trigger", Source::PadAxis(PadAxis::LeftTrigger)).unwrap();
        }
        rig.input.capture_next(CaptureFrom::Gamepad);
        rig.push(2, axis(0.55));
        rig.update(3);
        let source = rig.input.take_captured().unwrap();
        if rebind {
            rig.input.rebind("trigger", source).unwrap();
        } else {
            rig.input.enable_context(rig.input.map().context("main").unwrap(), 0);
        }
        rig.push(4, axis(0.95));
        assert_eq!(rig.update_for(5, "fire"), []);
        rig.push(6, axis(0.02));
        rig.push(7, axis(0.95));
        assert!(rig.update(8).contains(&ev("fire", Triggered, 7)));
        rig.push(9, axis(0.02));
        rig.focus_lost(10);
        rig.update(11);
        rig.push(12, axis(0.95));
        assert!(rig.update(13).contains(&ev("fire", Triggered, 12)));
        rig.push(14, axis(0.02));
        rig.focus_lost(15);
        rig.update(16);
        rig.input.capture_next(CaptureFrom::Gamepad);
        rig.push(17, axis(0.95));
        rig.update(18);
        assert_eq!(rig.input.take_captured(), Some(Source::PadAxis(PadAxis::RightTrigger)));
    }
}

#[test]
fn a_rejected_stick_still_tilted_leaves_the_next_capture_for_a_button() {
    let mut rig = Rig::new(map(r#"(name:"fire",kind:Button)"#, r#"(name:"main",bindings:[])"#), &["main"]);
    let tilt = |value| RawInput::PadAxis { pad: 0, axis: PadAxis::LeftX, value };
    rig.push(1, RawInput::GamepadAdded { pad: 0, kind: GamepadType::XboxOne });
    rig.input.capture_next(CaptureFrom::Gamepad);
    rig.push(2, tilt(0.6));
    rig.update(3);
    assert_eq!(rig.input.take_captured(), Some(Source::PadAxis(PadAxis::LeftX)));
    rig.input.capture_next(CaptureFrom::Gamepad);
    rig.push(4, tilt(0.62));
    rig.push(5, RawInput::PadButton { pad: 0, button: PadButton::North, down: true });
    rig.update(6);
    assert_eq!(rig.input.take_captured(), Some(Source::Pad(PadButton::North)));
}

#[test]
fn malformed_pointers_cancel_without_poisoning_later_motion() {
    let mut rig = Rig::new(drag_map(), &["main"]);
    rig.input.set_points_per_coordinate(0.5);
    rig.input.set_points_per_coordinate(f32::INFINITY);
    rig.push(1, RawInput::MouseAt { position: Vec2::NAN });
    rig.touch(2, 0, TouchPhase::Down, 5., 5.);
    rig.touch(3, 0, TouchPhase::Canceled, f32::NAN, 5.);
    let event = |t| {
        Event::MouseMotion(sapphire_platform::MouseMotionEvent {
            timestamp: ms(t),
            window: WindowId::from_raw(1),
            x: 20.,
            y: 0.,
            dx: 20.,
            dy: 0.,
        })
    };
    rig.input.handle_event(&event(4));
    rig.update(5);
    let pointers = rig.input.pointers();
    assert_eq!(pointers.len(), 3);
    assert!(pointers.iter().all(|p| p.position.is_finite()));
    assert_eq!(pointers[1].phase, sapphire_input::PointerPhase::Canceled);
    assert_eq!(pointers[2].position.x, 10.);
    assert_eq!(rig.value("pan").x, 10.);
    rig.input.set_relative_mouse(true);
    rig.input.handle_event(&event(6));
    rig.update(7);
    assert_eq!(rig.value("pan").x, 20.);
}

#[test]
fn synthetic_capture_requires_a_supported_key_or_connected_pad() {
    let mut rig = Rig::new(drag_map(), &["main"]);
    rig.input.capture_next(CaptureFrom::Keyboard);
    rig.push(1, RawInput::Key { scancode: Scancode(512), down: true });
    rig.update(2);
    assert!(rig.input.is_capturing());
    rig.input.capture_next(CaptureFrom::Gamepad);
    rig.push(3, RawInput::PadButton { pad: 0, button: PadButton::South, down: true });
    rig.push(4, RawInput::PadAxis { pad: 0, axis: PadAxis::LeftX, value: 1. });
    rig.update(5);
    assert!(rig.input.is_capturing());
    assert_eq!(rig.input.take_captured(), None);
}

#[test]
fn a_chord_opened_after_opposite_deltas_starts_at_its_first_motion() {
    let mut rig = Rig::new(drag_map(), &["main"]);
    rig.mouse(1, 10.);
    rig.mouse(2, -10.);
    rig.left(3, true);
    rig.mouse(4, 1.);
    assert_eq!(rig.update_for(16, "look"), [ev("look", Started, 4), ev("look", Triggered, 4)]);
}
