//! A desktop window's events, as egui hears them: the small part of `sapphire_debug`'s adapter a tool with
//! a mouse and a keyboard needs. That one also routes touches between an overlay and a game, and lives in a
//! crate with a renderer and a world behind it, which the editor doesn't link. Plain data in and out, so
//! it's tested with no window.

use egui::{Key, PointerButton, Pos2, Vec2};
use sapphire_platform::{
    Event, KeyEvent, Keycode, LifecycleEvent, Modifiers, MouseButton, Os, Scancode, TouchEvent, TouchPhase,
    WindowEvent,
};

/// An active drag follows the pointer. At release use the event's own position, even if the
/// pointer moved on in the same pass. A focus loss or cancellation has no final sample.
pub(crate) fn drag_position(input: &egui::InputState) -> Option<Pos2> {
    if input.pointer.primary_down() {
        if input.events.iter().any(|event| matches!(event, egui::Event::PointerGone)) {
            return None;
        }
        return input.pointer.interact_pos();
    }
    input.events.iter().find_map(|event| match event {
        egui::Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, .. } => Some(*pos),
        _ => None,
    })
}

/// Events waiting for the next pass.
#[derive(Debug)]
pub struct WindowInput {
    events: Vec<egui::Event>,
    modifiers: egui::Modifiers,
    /// Points per window coordinate.
    points_per_unit: f32,
    /// The window's size in points, which a pen's position (a share of the window) is scaled by.
    size_in_points: Vec2,
    /// The pen's pressure while it touches.
    pen: Option<f32>,
    /// Last contact pressure for the release pass, even on a tap within one pass.
    lifted: Option<f32>,
    /// Whether Cmd is egui's `command`.
    command_is_gui: bool,
    /// Whether anything has come since the last pass.
    woken: bool,
    /// Whether the window lost focus since the last pass.
    released: bool,
}

impl Default for WindowInput {
    fn default() -> Self {
        Self {
            events: Vec::new(),
            modifiers: egui::Modifiers::NONE,
            points_per_unit: 1.0,
            size_in_points: Vec2::ZERO,
            pen: None,
            lifted: None,
            command_is_gui: matches!(Os::CURRENT, Os::MacOs | Os::Ios),
            woken: true,
            released: false,
        }
    }
}

impl WindowInput {
    /// Takes the window's scale, for the events that follow.
    pub fn set_points_per_unit(&mut self, points_per_unit: f32) {
        self.points_per_unit = points_per_unit;
    }

    /// Takes the window's size in points, for the pen's events that follow (M6 T13b).
    pub fn set_size_in_points(&mut self, size: Vec2) {
        self.size_in_points = size;
    }

    fn at(&self, x: f32, y: f32) -> Pos2 {
        Pos2::new(x * self.points_per_unit, y * self.points_per_unit)
    }

    /// Whether a pass has something new to read.
    #[must_use]
    pub fn woken(&self) -> bool {
        self.woken
    }

    /// Takes what's queued for a pass.
    pub fn take(&mut self) -> Vec<egui::Event> {
        self.woken = false;
        std::mem::take(&mut self.events)
    }

    /// Whether the window lost focus since the last time this was asked, so nothing is held any more.
    pub fn take_released(&mut self) -> bool {
        std::mem::take(&mut self.released)
    }

    /// Translates a platform event.
    pub fn push(&mut self, event: &Event) {
        self.woken = true;
        match *event {
            Event::Key(key) => self.key(&key),
            Event::Text(text) => {
                let text: String = text.text().chars().filter(|c| !c.is_control()).collect();
                if !text.is_empty() {
                    self.events.push(egui::Event::Text(text));
                }
            }
            Event::MouseMotion(motion) => {
                self.events.push(egui::Event::PointerMoved(self.at(motion.x, motion.y)));
            }
            Event::MouseButton(button) => {
                let Some(pointer) = pointer_button(button.button) else { return };
                self.events.push(egui::Event::PointerButton {
                    pos: self.at(button.x, button.y),
                    button: pointer,
                    pressed: button.down,
                    modifiers: self.modifiers,
                });
            }
            Event::Touch(touch) if touch.finger.device().is_pen() => self.pen(&touch),
            Event::MouseWheel(wheel) => self.events.push(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: Vec2::new(wheel.x, wheel.y),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
                modifiers: self.modifiers,
            }),
            // Nothing stays held across a lost focus: a drag ends where it is, and is undoable.
            Event::Window { event: WindowEvent::FocusLost, .. }
            | Event::Lifecycle { event: LifecycleEvent::WillEnterBackground, .. } => {
                self.modifiers = egui::Modifiers::NONE;
                self.released = true;
                (self.pen, self.lifted) = (None, None);
                self.events.push(egui::Event::PointerGone);
                self.events.push(egui::Event::WindowFocused(false));
            }
            Event::Window { event: WindowEvent::FocusGained, .. } => {
                self.events.push(egui::Event::WindowFocused(true));
            }
            _ => {}
        }
    }

    /// A pen, which the platform gives as a touch of its own device (M6 T13b): the pointer, pressed while the pen
    /// touches, as egui hears a mouse, and its pressure kept beside egui's events ([`Self::take_pen_pressure`]),
    /// which the terrain brush reads. egui hears no touch, so it never takes the editor for a touch screen (a drag on
    /// a list would scroll it, a pen held still would right-click). A touch the platform cancels lets go with no
    /// click, as a lost focus does. A touch screen's fingers stay unheard: the editor is a tool for a mouse and a
    /// keyboard.
    fn pen(&mut self, touch: &TouchEvent) {
        let pos = Pos2::new(touch.x * self.size_in_points.x, touch.y * self.size_in_points.y);
        let pressed = match touch.phase {
            TouchPhase::Down => true,
            TouchPhase::Moved => {
                self.pen = Some(touch.pressure);
                self.events.push(egui::Event::PointerMoved(pos));
                return;
            }
            TouchPhase::Up => false,
            TouchPhase::Canceled => {
                (self.pen, self.lifted) = (None, None);
                self.released = true;
                self.events.push(egui::Event::PointerGone);
                return;
            }
        };
        if pressed {
            self.pen = Some(touch.pressure);
        } else {
            self.lifted = self.pen.take();
        }
        self.events.push(egui::Event::PointerMoved(pos));
        let modifiers = self.modifiers;
        self.events.push(egui::Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers,
        });
    }

    /// The pen's pressure for a pass, `0.0..=1.0` as the platform gives it: while it touches, or the pressure of a
    /// final stroke sample in the release pass. Later passes have no pen pressure.
    pub fn take_pen_pressure(&mut self) -> Option<f32> {
        let lifted = self.lifted.take();
        self.pen.or(lifted)
    }

    fn key(&mut self, key: &KeyEvent) {
        self.modifiers = modifiers(key.modifiers, self.command_is_gui);
        let Some(logical) = logical_key(key.keycode, key.scancode) else {
            self.events.push(egui::Event::ModifiersChanged(self.modifiers));
            return;
        };
        self.events.push(egui::Event::Key {
            key: logical,
            physical_key: None,
            pressed: key.down,
            repeat: key.repeat,
            modifiers: self.modifiers,
        });
    }
}

fn modifiers(held: Modifiers, command_is_gui: bool) -> egui::Modifiers {
    egui::Modifiers {
        alt: held.alt,
        ctrl: held.ctrl,
        shift: held.shift,
        mac_cmd: command_is_gui && held.gui,
        command: if command_is_gui { held.gui } else { held.ctrl },
    }
}

fn pointer_button(button: MouseButton) -> Option<PointerButton> {
    Some(match button {
        MouseButton::Left => PointerButton::Primary,
        MouseButton::Right => PointerButton::Secondary,
        MouseButton::Middle => PointerButton::Middle,
        MouseButton::X1 => PointerButton::Extra1,
        MouseButton::X2 => PointerButton::Extra2,
        MouseButton::Other(_) => return None,
    })
}

/// The keypad's Enter, which the platform names no key for: as SDL's `SDL_SCANCODE_KP_ENTER`.
const KEYPAD_ENTER: Scancode = Scancode(88);

/// The key as the layout names it: the character it types, or the key that types none in that position.
fn logical_key(keycode: Keycode, scancode: Scancode) -> Option<Key> {
    let typed = keycode.to_char().and_then(|c| Key::from_name(&c.to_ascii_uppercase().to_string()));
    typed.or_else(|| {
        Some(match scancode {
            Scancode::RETURN | KEYPAD_ENTER => Key::Enter,
            Scancode::ESCAPE => Key::Escape,
            Scancode::BACKSPACE => Key::Backspace,
            Scancode::TAB => Key::Tab,
            Scancode::SPACE => Key::Space,
            Scancode::HOME => Key::Home,
            Scancode::END => Key::End,
            Scancode::PAGE_UP => Key::PageUp,
            Scancode::PAGE_DOWN => Key::PageDown,
            Scancode::DELETE => Key::Delete,
            Scancode::LEFT => Key::ArrowLeft,
            Scancode::RIGHT => Key::ArrowRight,
            Scancode::UP => Key::ArrowUp,
            Scancode::DOWN => Key::ArrowDown,
            _ => return None,
        })
    })
}

#[cfg(test)]
mod tests {
    use sapphire_platform::{MouseButtonEvent, MouseMotionEvent, Timestamp, WindowId};

    use super::*;

    fn key(scancode: Scancode, keycode: u32, held: Modifiers) -> Event {
        Event::Key(KeyEvent {
            timestamp: Timestamp::from_nanos(0),
            window: WindowId::from_raw(1),
            scancode,
            keycode: Keycode(keycode),
            modifiers: held,
            down: true,
            repeat: false,
        })
    }

    fn keys_of(events: &[egui::Event]) -> Vec<Key> {
        events
            .iter()
            .filter_map(|event| match event {
                egui::Event::Key { key, .. } => Some(*key),
                _ => None,
            })
            .collect()
    }

    /// The keys the editor's shortcuts read, each by what SDL sends for it.
    #[test]
    fn the_shortcuts_keys_arrive() {
        let mut input = WindowInput::default();
        let none = Modifiers::default();
        input.push(&key(Scancode::S, u32::from('s'), Modifiers { gui: true, ..none }));
        input.push(&key(Scancode::Z, u32::from('z'), none));
        input.push(&key(Scancode::LEFT_BRACKET, u32::from('['), none));
        input.push(&key(Scancode::RIGHT_BRACKET, u32::from(']'), none));
        input.push(&key(Scancode::COMMA, u32::from(','), none));
        input.push(&key(Scancode::PERIOD, u32::from('.'), none));
        input.push(&key(Scancode::SPACE, u32::from(' '), none));
        input.push(&key(Scancode::DELETE, (1 << 30) | 76, none));
        input.push(&key(Scancode::BACKSPACE, 8, none));
        input.push(&key(Scancode::LEFT, (1 << 30) | 80, none));
        input.push(&key(Scancode::RIGHT, (1 << 30) | 79, none));
        input.push(&key(Scancode::HOME, (1 << 30) | 74, none));
        input.push(&key(Scancode::END, (1 << 30) | 77, none));
        let events = input.take();
        assert_eq!(
            keys_of(&events),
            [
                Key::S,
                Key::Z,
                Key::OpenBracket,
                Key::CloseBracket,
                Key::Comma,
                Key::Period,
                Key::Space,
                Key::Delete,
                Key::Backspace,
                Key::ArrowLeft,
                Key::ArrowRight,
                Key::Home,
                Key::End,
            ]
        );
    }

    #[test]
    fn the_keypads_enter_is_enter() {
        let mut input = WindowInput::default();
        input.push(&key(Scancode(88), (1 << 30) | 88, Modifiers::default()));
        assert_eq!(keys_of(&input.take()), [Key::Enter]);
    }

    #[test]
    fn command_is_the_platforms_own() {
        let held = Modifiers { gui: true, ..Modifiers::default() };
        assert!(modifiers(held, true).command && modifiers(held, true).mac_cmd);
        assert!(!modifiers(held, false).command);
        let held = Modifiers { ctrl: true, ..Modifiers::default() };
        assert!(modifiers(held, false).command && !modifiers(held, true).command);
    }

    #[test]
    fn the_mouse_arrives_in_points() {
        let mut input = WindowInput::default();
        input.set_points_per_unit(0.5);
        let (timestamp, window) = (Timestamp::from_nanos(0), WindowId::from_raw(1));
        input.push(&Event::MouseMotion(MouseMotionEvent {
            timestamp,
            window,
            x: 100.0,
            y: 40.0,
            dx: 0.0,
            dy: 0.0,
        }));
        input.push(&Event::MouseButton(MouseButtonEvent {
            timestamp,
            window,
            button: MouseButton::Left,
            down: true,
            clicks: 1,
            x: 100.0,
            y: 40.0,
        }));
        assert!(input.woken());
        let events = input.take();
        assert!(!input.woken());
        assert!(matches!(events[0], egui::Event::PointerMoved(at) if at == Pos2::new(50.0, 20.0)));
        assert!(matches!(
            events[1],
            egui::Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, .. }
                if pos == Pos2::new(50.0, 20.0)
        ));
    }

    /// A pen moves and presses the pointer, where its share of the window puts it, with its pressure kept beside
    /// egui's events, which hear no touch; a cancelled touch lets go with no click; a finger on a touch screen is
    /// unheard.
    #[test]
    fn a_pen_presses_the_pointer_with_its_pressure_beside() {
        use sapphire_platform::{FingerId, TouchDeviceId};
        let mut input = WindowInput::default();
        input.set_size_in_points(Vec2::new(800.0, 600.0));
        let touch = |finger, phase, pressure| {
            Event::Touch(TouchEvent {
                timestamp: Timestamp::from_nanos(0),
                window: WindowId::from_raw(1),
                finger,
                phase,
                x: 0.25,
                y: 0.5,
                pressure,
            })
        };
        input.push(&touch(FingerId::new(TouchDeviceId::from_raw(7), 0), TouchPhase::Down, 1.0));
        assert!(input.take().is_empty(), "a finger is unheard");
        // SDL's pen's touch device, `SDL_PEN_TOUCHID`.
        let pen = FingerId::new(TouchDeviceId::from_raw(u64::MAX - 1), 0);
        assert!(pen.device().is_pen());
        input.push(&touch(pen, TouchPhase::Down, 0.4));
        assert_eq!(input.take_pen_pressure(), Some(0.4));
        input.push(&touch(pen, TouchPhase::Moved, 0.7));
        assert_eq!(input.take_pen_pressure(), Some(0.7));
        input.push(&touch(pen, TouchPhase::Up, 0.0));
        assert_eq!(input.take_pen_pressure(), Some(0.7), "the release uses the last contact pressure");
        assert_eq!(input.take_pen_pressure(), None, "none after the release pass");
        let events = input.take();
        let at = Pos2::new(200.0, 300.0);
        assert!(
            events.iter().all(|event| !matches!(event, egui::Event::Touch { .. })),
            "egui hears no touch"
        );
        assert!(matches!(events[0], egui::Event::PointerMoved(pos) if pos == at));
        assert!(matches!(events[1], egui::Event::PointerButton { pressed: true, pos, .. } if pos == at));
        assert!(matches!(events.last(), Some(egui::Event::PointerButton { pressed: false, .. })));

        input.push(&touch(pen, TouchPhase::Down, 0.5));
        input.take();
        input.push(&touch(pen, TouchPhase::Canceled, 0.5));
        let events = input.take();
        assert!(events.iter().all(|event| !matches!(event, egui::Event::PointerButton { .. })), "no click");
        assert!(events.iter().any(|event| matches!(event, egui::Event::PointerGone)));
        assert!(input.take_released(), "let go of, as a lost focus is");
        assert_eq!(input.take_pen_pressure(), None);

        // A tap whose down and up come before a pass presses at its own pressure, once.
        input.push(&touch(pen, TouchPhase::Down, 0.3));
        input.push(&touch(pen, TouchPhase::Up, 0.0));
        assert_eq!(input.take_pen_pressure(), Some(0.3));
        assert_eq!(input.take_pen_pressure(), None);
        // A lost focus forgets the pen, whose up may go to another window.
        input.push(&touch(pen, TouchPhase::Down, 0.6));
        input.push(&Event::Window {
            timestamp: Timestamp::from_nanos(0),
            window: WindowId::from_raw(1),
            event: WindowEvent::FocusLost,
        });
        assert_eq!(input.take_pen_pressure(), None);
    }

    #[test]
    fn a_lost_focus_lets_everything_go() {
        let mut input = WindowInput::default();
        let held = Modifiers { shift: true, ..Modifiers::default() };
        input.push(&key(Scancode::S, u32::from('s'), held));
        input.push(&Event::Window {
            timestamp: Timestamp::from_nanos(0),
            window: WindowId::from_raw(1),
            event: WindowEvent::FocusLost,
        });
        assert!(input.take_released());
        assert!(!input.take_released(), "once");
        assert_eq!(input.modifiers, egui::Modifiers::NONE);
        let events = input.take();
        assert!(events.iter().any(|event| matches!(event, egui::Event::PointerGone)));
        assert!(events.iter().any(|event| matches!(event, egui::Event::WindowFocused(false))));
    }
}
