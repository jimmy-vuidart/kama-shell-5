//! Input events: shortcuts, focus on click, title bar buttons. The events
//! are dispatched here; `keyboard`, `pointer`, `gesture`, `hit` and
//! `overlay` hold the rest.

mod gesture;
mod hit;
mod keyboard;
mod overlay;
mod pointer;

use hit::model_point;

use coquille_model::{Insets, Lifted, Point as ModelPoint, Rect, Size, WindowId};
use smithay::backend::input::{
    AbsolutePositionEvent, Axis, AxisSource, ButtonState, Event, InputBackend, InputEvent,
    InputTime, KeyState, KeyboardKeyEvent, PointerAxisEvent, PointerButtonEvent,
    PointerMotionEvent, Switch, SwitchState, SwitchToggleEvent,
};

use smithay::desktop::{LayerSurface, WindowSurfaceType};
use smithay::input::keyboard::{FilterResult, Keycode, Keysym};
use smithay::input::pointer::{
    AxisFrame, ButtonEvent, CursorIcon, CursorImageStatus, MotionEvent, RelativeMotionEvent,
};

use std::time::Duration;

use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::wayland_server::Resource;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Logical, Point, SERIAL_COUNTER};
use smithay::wayland::compositor::RegionAttributes;
use smithay::wayland::pointer_constraints::{PointerConstraint, with_pointer_constraint};
use smithay::wayland::seat::WaylandFocus;
use smithay::wayland::shell::wlr_layer::Layer;
use tracing::{debug, info, warn};

use crate::debug::Step;
use crate::decoration::layout::{TitlebarButton, TitlebarLayout};
use crate::game::confine;
use crate::outputs::cross;
use crate::render::scene::Shape;
use crate::resize::Edges;
use crate::shell::ManagedWindow;
use crate::shortcuts::{Action, KeyPress, action_for, action_for_locked, settings_command};
use crate::state::State;
use crate::theme::Rgba;

/// Linux input codes of the mouse buttons.
const BTN_LEFT: u32 = 0x110;

const BTN_RIGHT: u32 = 0x111;

const BTN_MIDDLE: u32 = 0x112;

/// How far one notch of a mouse wheel scrolls, as libinput reports it.
const WHEEL_NOTCH: f64 = 15.0;

/// How far the pointer must travel, button held, before a press on the
/// title bar of a floating window becomes a drag.
const DRAG_THRESHOLD: f64 = 8.0;

/// How far a window over its whole screen must be dragged by its title bar
/// before the screens it can go to show: a click that slips is not a move.
const MOVE_SCREEN_THRESHOLD: f64 = 32.0;

/// What lies under a point of the global space.
#[derive(Debug, Default)]
struct Hit {
    window: Option<WindowId>,
    /// The client surface there, with its position.
    surface: Option<(WlSurface, Point<f64, Logical>)>,
    /// The point is on the window's title bar.
    titlebar: bool,
    button: Option<TitlebarButton>,
    /// The point is on these edges of a floating window.
    resize: Option<Edges>,
    /// The panel of the shell there (a side bar, a launcher).
    panel: Option<LayerSurface>,
}

/// How a client holds the pointer where it is (pointer-constraints).
enum Hold {
    /// The pointer does not move: only the distances travelled are sent.
    Locked,
    /// The pointer stays on the surface, inside this region of it if any.
    Confined(Option<RegionAttributes>),
}

/// What a press on a title bar becomes once the pointer has travelled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drag {
    /// A floating window: it follows the pointer.
    Move,
    /// A window over its whole screen: the other screens it can go to are
    /// shown, and releasing on one moves it there.
    MoveScreen,
}

/// What the left mouse button is doing since it went down.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Gesture {
    /// Down on a title bar, not moved yet: a click, or the start of `drag`.
    Pressed {
        window: WindowId,
        at: Point<f64, Logical>,
        button: Option<TitlebarButton>,
        drag: Drag,
    },
    /// Dragging edges of a floating window. `from` is where the pointer went
    /// down and `frame` what the window was then, in the global space.
    Resizing {
        window: WindowId,
        edges: Edges,
        from: Point<f64, Logical>,
        frame: Rect,
    },
    /// Dragging a floating window by its title bar: it follows the pointer.
    /// `grab` is where the pointer holds it, from its corner, and `width`
    /// how wide it was then; `lifted` is where it stood before: `Escape`
    /// puts it back there.
    Moving {
        window: WindowId,
        grab: Point<f64, Logical>,
        width: i32,
        lifted: Option<Lifted>,
    },
    /// Dragging a window over its whole screen by its title bar, to drop it
    /// onto another screen.
    MovingScreen { window: WindowId },
}

impl Gesture {
    /// The window this gesture acts on, if any.
    pub fn window(&self) -> Option<WindowId> {
        match *self {
            Self::Pressed { window, .. }
            | Self::Resizing { window, .. }
            | Self::Moving { window, .. }
            | Self::MovingScreen { window } => Some(window),
        }
    }
}

/// A key that acts on the window switcher while it is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SwitcherKey {
    Step(bool),
    Cancel,
    Finish,
}

/// What the pointer is doing during an interactive screenshot selection.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ScreenshotMode {
    /// Waiting for the left button to go down.
    SelectingRegion,
    /// Dragging a selection rectangle from `start` to `current`.
    DraggingRegion {
        start: Point<f64, Logical>,
        current: Point<f64, Logical>,
    },
}

impl State {
    pub fn process_input_event<I: InputBackend>(&mut self, event: InputEvent<I>) {
        match event {
            InputEvent::Keyboard { event, .. } => {
                let keycode = event.key_code();
                let key_state = event.state();
                if self.handle_idle_key(keycode.raw(), key_state) {
                    return;
                }
                self.key(keycode, key_state, Event::time(&event));
            }
            InputEvent::PointerMotion { event, .. } => {
                if self.handle_idle_motion() {
                    return;
                }
                self.pointer_relative(event.delta(), event.delta_unaccel(), event.time());
            }
            // The nested window: a position inside the whole canvas.
            InputEvent::PointerMotionAbsolute { event, .. } => {
                if self.handle_idle_motion() {
                    return;
                }
                let canvas = self.shell.screens.iter().fold((0, 0), |size, screen| {
                    (
                        size.0.max(screen.rect.right()),
                        size.1.max(screen.rect.bottom()),
                    )
                });
                let location = event.position_transformed(canvas.into());
                self.pointer_absolute(location, event.time());
            }
            InputEvent::PointerButton { event, .. } => {
                let button = event.button_code();
                let button_state = event.state();
                if self.handle_idle_button(button, button_state) {
                    return;
                }
                // No clicking on a desktop the startup splash still hides.
                if self.splash.is_some() {
                    return;
                }
                self.pointer_button(button, button_state, event.time());
            }
            InputEvent::PointerAxis { event, .. } => {
                if self.handle_idle_other()
                    || self.splash.is_some()
                    || self.screenshot_mode.is_some()
                {
                    return;
                }
                self.on_axis::<I>(event);
            }
            InputEvent::TouchDown { .. }
            | InputEvent::TouchMotion { .. }
            | InputEvent::TouchUp { .. }
            | InputEvent::TouchCancel { .. }
            | InputEvent::GestureSwipeBegin { .. }
            | InputEvent::GestureSwipeUpdate { .. }
            | InputEvent::GestureSwipeEnd { .. }
            | InputEvent::GesturePinchBegin { .. }
            | InputEvent::GesturePinchUpdate { .. }
            | InputEvent::GesturePinchEnd { .. }
            | InputEvent::GestureHoldBegin { .. }
            | InputEvent::GestureHoldEnd { .. } => {
                let _ = self.handle_idle_other();
            }
            // Closing the lid is logind's business (it suspends the machine
            // when nobody holds it back, and nothing here does). Opened
            // again, every screen is drawn whole: one woken from sleep may
            // have lost its image.
            InputEvent::SwitchToggle { event } if event.switch() == Some(Switch::Lid) => {
                let closed = event.state() == SwitchState::On;
                info!(closed, "lid");
                if !closed {
                    self.wake_idle();
                    self.redraw_whole();
                    self.queue_redraw();
                }
            }
            _ => {}
        }
    }

    /// Puts the pointer in the middle of the main screen: the center one, or
    /// the first one.
    pub fn center_pointer(&mut self) {
        let screens = &self.shell.screens;
        let main = screens
            .iter()
            .find(|screen| screen.role == coquille_model::OutputRole::Center)
            .or(screens.first());
        if let Some(rect) = main.map(|screen| screen.rect) {
            let middle = (
                f64::from(rect.x) + f64::from(rect.w) / 2.0,
                f64::from(rect.y) + f64::from(rect.h) / 2.0,
            );
            self.pointer_moved(middle.into(), InputTime::now());
        }
    }

    /// Plays one step of a debug input script.
    pub fn debug_input(&mut self, step: Step) {
        let time = InputTime::now();
        match step {
            Step::Move { x, y } => self.pointer_absolute((x, y).into(), time),
            Step::Relative { dx, dy } => {
                self.pointer_relative((dx, dy).into(), (dx, dy).into(), time);
            }
            Step::Click | Step::RightClick | Step::MiddleClick => {
                let button = match step {
                    Step::RightClick => BTN_RIGHT,
                    Step::MiddleClick => BTN_MIDDLE,
                    _ => BTN_LEFT,
                };
                self.pointer_button(button, ButtonState::Pressed, time);
                self.pointer_button(button, ButtonState::Released, time);
            }
            Step::Wheel(notches) => {
                let Some(pointer) = self.seat.get_pointer() else {
                    return;
                };
                let frame = AxisFrame::new(time)
                    .source(AxisSource::Wheel)
                    .value(Axis::Vertical, f64::from(notches) * WHEEL_NOTCH)
                    .v120(Axis::Vertical, notches * 120);
                pointer.axis(self, frame);
                pointer.frame(self);
            }
            Step::ButtonDown => self.pointer_button(BTN_LEFT, ButtonState::Pressed, time),
            Step::ButtonUp => self.pointer_button(BTN_LEFT, ButtonState::Released, time),
            Step::Press(keycode) => self.key(Keycode::new(keycode), KeyState::Pressed, time),
            Step::Release(keycode) => self.key(Keycode::new(keycode), KeyState::Released, time),
        }
    }
}
