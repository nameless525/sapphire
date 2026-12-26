//! A menu's controls (M3 U5): keyboard, gamepad, mouse and fingers, as one [`UiInput`] a frame.
//!
//! The menu has its own [`InputSystem`], with its own map ([`MENU_BINDINGS`]), so a game's bindings and
//! a menu's never meet, and opening one is reading the other. What a direction means is `sapphire_ui`'s:
//! here it's only made one press at a time.

use sapphire_input::{
    ActionEventKind, ActionId, ActionKind, InputBindings, InputMap, InputSystem, MapError, Pointer,
    PointerPhase, RawInput, RebindError, Timestamp,
};
use sapphire_math::Vec2;
use sapphire_platform::Event;
use sapphire_ui::{UiInput, UiPointer, UiPointerKind, UiPointerPhase, UiStep};

/// The default bindings, compiled in.
pub const MENU_BINDINGS: &str = include_str!("../menu_bindings.ron");

/// The context [`MENU_BINDINGS`] binds in.
pub const MENU_CONTEXT: &str = "menu";

/// A direction held this long, in nanoseconds, starts to repeat.
const REPEAT_AFTER: u64 = 400_000_000;

/// And comes round this often, in nanoseconds.
const REPEAT_EVERY: u64 = 120_000_000;

/// How far a stick goes before it's a direction, and how far back before it isn't. The gap between them
/// is what keeps one held near the line from pressing again and again.
const STICK_ON: f32 = 0.5;
const STICK_OFF: f32 = 0.35;

/// The default bindings as a document, to rebind by editing.
pub fn menu_bindings() -> Result<InputBindings, MapError> {
    Ok(sapphire_serialize::from_ron(MENU_BINDINGS)?)
}

/// What a menu can't start with.
#[derive(Debug, thiserror::Error)]
pub enum MenuError {
    #[error(transparent)]
    Map(#[from] MapError),
    #[error("the bindings have no action or context `{0}`")]
    Missing(&'static str),
    #[error("menu action `{name}` is {found:?}, expected {expected:?}")]
    WrongActionKind { name: &'static str, found: ActionKind, expected: ActionKind },
    #[error(transparent)]
    Rebind(#[from] RebindError),
}

#[derive(Debug, Clone, Copy)]
struct MenuIds {
    moves: ActionId,
    confirm: ActionId,
    back: ActionId,
    pause: Option<ActionId>,
    scroll: ActionId,
    page: Option<ActionId>,
}

impl MenuIds {
    fn new(map: &InputMap) -> Result<Self, MenuError> {
        let of_kind = |name: &'static str, expected: ActionKind| {
            let id = map.action(name).ok_or(MenuError::Missing(name))?;
            let found = map.action_kind(id);
            if found != expected {
                return Err(MenuError::WrongActionKind { name, found, expected });
            }
            Ok(id)
        };
        Ok(Self {
            moves: of_kind("ui_move", ActionKind::Axis2D)?,
            confirm: of_kind("ui_confirm", ActionKind::Button)?,
            back: of_kind("ui_back", ActionKind::Button)?,
            pause: map.action("ui_pause").map(|_| of_kind("ui_pause", ActionKind::Button)).transpose()?,
            scroll: of_kind("ui_scroll", ActionKind::Axis2D)?,
            page: map.action("ui_page").map(|_| of_kind("ui_page", ActionKind::Axis1D)).transpose()?,
        })
    }
}

/// One menu's keyboard, gamepad, mouse and fingers, read as one [`UiInput`] a frame.
#[derive(Debug)]
pub struct MenuControls {
    input: InputSystem,
    ids: Option<MenuIds>,
    /// The direction held, and when it next comes round.
    held: Option<(UiStep, Timestamp)>,
    pointers: Vec<UiPointer>,
    player_scale: f32,
    pause_up: bool,
}

impl MenuControls {
    /// Controls on the default bindings.
    pub fn with_defaults() -> Result<Self, MenuError> {
        Self::new(InputMap::new(menu_bindings()?)?)
    }

    /// Controls on `map`, which has [`MENU_BINDINGS`]' actions and context, however it binds them.
    pub fn new(map: InputMap) -> Result<Self, MenuError> {
        let ids = MenuIds::new(&map)?;
        let context = map.context(MENU_CONTEXT).ok_or(MenuError::Missing(MENU_CONTEXT))?;
        let mut input = InputSystem::new(map);
        input.enable_context(context, 0);
        Ok(Self {
            input,
            ids: Some(ids),
            held: None,
            pointers: Vec::with_capacity(32),
            player_scale: 1.0,
            pause_up: false,
        })
    }

    /// The input system: the last-used device, and a remap's capture.
    pub fn input(&self) -> &InputSystem {
        &self.input
    }

    /// Changes bindings atomically. A rejected map leaves the current one active.
    pub fn replace_bindings(&mut self, map: InputMap) -> Result<(), MenuError> {
        let ids = MenuIds::new(&map)?;
        map.context(MENU_CONTEXT).ok_or(MenuError::Missing(MENU_CONTEXT))?;
        self.input.replace_bindings(map)?;
        self.ids = Some(ids);
        self.held = None;
        Ok(())
    }

    /// The input system, for rebinding and a remap's capture. Use [`Self::replace_bindings`]
    /// for a new document. If a caller replaces it directly with an incompatible map, the
    /// menu ignores input until a compatible map is restored.
    pub fn input_mut(&mut self) -> &mut InputSystem {
        self.ids = None;
        &mut self.input
    }

    /// The player's own UI scale (spec §6.8), which a pointer's position is divided by to reach UI
    /// points: what `UiMetrics::of_window` was given.
    pub fn set_player_scale(&mut self, scale: f32) {
        self.player_scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
    }

    /// Whether the pause's own screen takes the next [`Self::update`]: there, the press that opens the pause
    /// from play goes back, as `ui_back` does. On any other screen it does nothing.
    pub fn set_pause_up(&mut self, up: bool) {
        self.pause_up = up;
    }

    /// Queues a platform event for the next [`Self::update`].
    pub fn handle_event(&mut self, event: &Event) {
        self.input.handle_event(event);
    }

    /// Queues raw input for the next [`Self::update`], as a test or a replay does.
    pub fn push(&mut self, at: Timestamp, input: RawInput) {
        self.input.push(at, input);
    }

    /// What the player asked of the screen since the last update, for `UiTree::input`.
    pub fn update(&mut self, now: Timestamp) -> UiInput<'_> {
        profiling::scope!("MenuControls::update");
        self.input.update(now);
        let Some(ids) = self.ids.or_else(|| MenuIds::new(self.input.map()).ok()) else {
            self.held = None;
            return UiInput::default();
        };
        self.ids = Some(ids);
        let step = self.step(now, ids.moves);
        self.pointers.clear();
        for pointer in self.input.pointers() {
            let (id, kind) = match pointer.pointer {
                Pointer::Mouse => (u32::MAX, UiPointerKind::Mouse),
                Pointer::Finger(finger) => (finger as u32, UiPointerKind::Touch),
            };
            let phase = match pointer.phase {
                PointerPhase::Down => UiPointerPhase::Down,
                PointerPhase::Moved => UiPointerPhase::Move,
                PointerPhase::Up => UiPointerPhase::Up,
                PointerPhase::Canceled => UiPointerPhase::Cancel,
            };
            self.pointers.push(UiPointer {
                id,
                kind,
                phase,
                position: pointer.position / self.player_scale,
                at: pointer.timestamp,
            });
        }
        let mut scroll = self.input.state(ids.scroll).value();
        let mut scroll_focus =
            matches!(self.input.last_device(), Some(sapphire_input::DeviceKind::Gamepad(_)));
        if let Some(page) = ids.page {
            for event in self.input.events() {
                if event.action == page && event.kind == ActionEventKind::Triggered {
                    scroll_focus = true;
                    scroll.y += event.value.x;
                }
            }
        }
        let fired = |action: ActionId| self.input.state(action).fire_count() > 0;
        UiInput {
            step,
            confirm: fired(ids.confirm),
            back: fired(ids.back) || (self.pause_up && ids.pause.is_some_and(fired)),
            scroll,
            scroll_focus,
            pointers: &self.pointers,
        }
    }

    /// The direction this frame presses, if any: at once, then after a wait, then steadily. At most one
    /// a frame, however late the frame.
    fn step(&mut self, now: Timestamp, moves: ActionId) -> Option<UiStep> {
        // A release and another press can both fit between frames. The second starts a new repeat
        // interval even when the direction at the end is unchanged.
        if self
            .input
            .events()
            .iter()
            .any(|event| event.action == moves && event.kind == ActionEventKind::Completed)
        {
            self.held = None;
        }
        let value = self.input.state(moves).value();
        let Some(direction) = direction_of(value, self.held.map(|(step, _)| step)) else {
            self.held = None;
            // Nothing's held now, and a tap may have come and gone inside the frame.
            return self
                .input
                .events()
                .iter()
                .filter(|event| event.action == moves && event.kind != ActionEventKind::Completed)
                .find_map(|event| direction_of(event.value, None));
        };
        let after = |nanos: u64| Timestamp::from_nanos(now.as_nanos().saturating_add(nanos));
        match self.held {
            Some((step, next)) if step == direction => {
                if now < next {
                    return None;
                }
                self.held = Some((step, after(REPEAT_EVERY)));
            }
            _ => self.held = Some((direction, after(REPEAT_AFTER))),
        }
        Some(direction)
    }
}

/// How far `step` is along `value`.
fn along(step: UiStep, value: Vec2) -> f32 {
    match step {
        UiStep::Up => value.y,
        UiStep::Down => -value.y,
        UiStep::Left => -value.x,
        UiStep::Right => value.x,
    }
}

/// The direction `value` means: `held`, while it's still that way, or its larger axis.
fn direction_of(value: Vec2, held: Option<UiStep>) -> Option<UiStep> {
    if let Some(held) = held
        && along(held, value) >= STICK_OFF
    {
        return Some(held);
    }
    let step = if value.x.abs() > value.y.abs() {
        if value.x > 0.0 { UiStep::Right } else { UiStep::Left }
    } else if value.y > 0.0 {
        UiStep::Up
    } else {
        UiStep::Down
    };
    (along(step, value) >= STICK_ON).then_some(step)
}
