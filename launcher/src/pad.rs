//! The controller, read by `gilrs` on its own thread for the whole launcher (#273).
//!
//! `gilrs` on macOS opens a thread with the IOHIDManager that never ends, so there is a single
//! reader, opened with the window. A press goes to whoever waits for one ([`listen`]: Controls'
//! Identify); otherwise it becomes a [`Nav`] on the channel the window reads ([`navigation`]),
//! and a held direction repeats. The window maps a [`Nav`] onto GPUI's own focus (`app.rs`).
//!
//! The focus shows only while the pad drives ([`visible`]), and the screen follows it: [`reveal`]
//! notes where the focused row is as it is drawn and [`follow`] scrolls to it.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use gilrs::{Axis, Button, EventType, Gilrs};
use gpui::{
    App, Bounds, Div, FocusHandle, InteractiveElement, IntoElement, ParentElement, Pixels,
    ScrollHandle, SharedString, Styled, Window, canvas, div, px,
};
use smol::channel::{Receiver, Sender};

/// A button pressed on the controller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    /// The input's SDL name (`a`, `leftshoulder`, `dpup`…).
    Input(&'static str),
    /// A button `gilrs` does not know or that has no SDL name.
    Unknown,
}

/// A direction of the D-pad or the left stick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    Up,
    Down,
    Left,
    Right,
}

impl Dir {
    /// Down and right go forward in the focus order, up and left back.
    pub fn forward(self) -> bool {
        matches!(self, Dir::Down | Dir::Right)
    }

    /// The arrow key an open menu reads.
    pub fn key(self) -> &'static str {
        match self {
            Dir::Up => "up",
            Dir::Down => "down",
            Dir::Left => "left",
            Dir::Right => "right",
        }
    }
}

/// What the controller asks of the launcher.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nav {
    /// The D-pad or the left stick, once on the press and again while held.
    Move(Dir),
    /// A (the bottom face button) went down (`true`) or up: Enter, which clicks on its release.
    Accept(bool),
    /// B (the right face button).
    Back,
    Start,
    /// LB (-1) or RB (+1).
    Section(i8),
}

/// Whoever is waiting for the next button.
static WAITING: Mutex<Option<Sender<Press>>> = Mutex::new(None);
/// Why the reader did not open.
static ERROR: Mutex<Option<String>> = Mutex::new(None);
static STARTED: OnceLock<()> = OnceLock::new();
/// The navigation the window reads; unbounded, so the reader never waits for the window.
static NAV: OnceLock<(Sender<Nav>, Receiver<Nav>)> = OnceLock::new();

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn nav_channel() -> &'static (Sender<Nav>, Receiver<Nav>) {
    NAV.get_or_init(smol::channel::unbounded)
}

/// Opens the reader, only once. Opening before capturing lets `gilrs` see
/// the controllers already connected.
pub fn start() {
    STARTED.get_or_init(|| {
        let spawned = thread::Builder::new().name("gamepad".into()).spawn(read);
        if let Err(error) = spawned {
            *lock(&ERROR) = Some(prep::tr!(
                "não abriu a thread do controle: {error}",
                "could not start the controller thread: {error}"
            ));
        }
    });
}

/// The next button pressed on any controller arrives through the channel, instead of becoming
/// navigation. A new `listen` removes the previous one.
pub fn listen() -> Result<Receiver<Press>, String> {
    start();
    if let Some(error) = lock(&ERROR).clone() {
        return Err(error);
    }
    let (sender, receiver) = smol::channel::bounded(1);
    *lock(&WAITING) = Some(sender);
    Ok(receiver)
}

/// Opens the reader and gives the navigation it sends. The window is its one reader.
pub fn navigation() -> Receiver<Nav> {
    start();
    nav_channel().1.clone()
}

/// How long a held direction waits before it repeats, and how often it repeats then.
const REPEAT_DELAY: Duration = Duration::from_millis(400);
const REPEAT_RATE: Duration = Duration::from_millis(110);
/// How far the left stick goes before it counts as a direction, and how far back it comes before
/// it lets go: the gap keeps a stick resting near the edge from flickering.
const STICK_PRESS: f32 = 0.6;
const STICK_RELEASE: f32 = 0.35;

/// The directions held on the D-pad and the stick, and when the held one sends again.
#[derive(Default)]
struct Held {
    dpad: Option<Dir>,
    stick: Option<Dir>,
    x: f32,
    y: f32,
    next: Option<Instant>,
}

impl Held {
    fn dir(&self) -> Option<Dir> {
        self.dpad.or(self.stick)
    }

    /// A direction went down: it moves now and repeats after [`REPEAT_DELAY`].
    fn start(&mut self, dir: Dir, now: Instant) -> Nav {
        self.next = Some(now + REPEAT_DELAY);
        Nav::Move(dir)
    }

    fn stop(&mut self) {
        if self.dir().is_none() {
            self.next = None;
        }
    }

    fn press_dpad(&mut self, dir: Dir, now: Instant) -> Nav {
        self.dpad = Some(dir);
        self.start(dir, now)
    }

    fn release_dpad(&mut self, dir: Dir) {
        if self.dpad == Some(dir) {
            self.dpad = None;
            self.stop();
        }
    }

    /// One stick axis moved; a new direction moves at once.
    fn stick(&mut self, axis: Axis, value: f32, now: Instant) -> Option<Nav> {
        match axis {
            Axis::LeftStickX => self.x = value,
            Axis::LeftStickY => self.y = value,
            _ => return None,
        }
        let dir = stick_dir(self.x, self.y, self.stick.is_some());
        if dir == self.stick {
            return None;
        }
        self.stick = dir;
        match dir {
            Some(dir) => Some(self.start(dir, now)),
            None => {
                self.stop();
                None
            }
        }
    }

    /// The held direction again, once its time comes.
    fn tick(&mut self, now: Instant) -> Option<Nav> {
        let at = self.next?;
        if now < at {
            return None;
        }
        let dir = self.dir()?;
        self.next = Some(now + REPEAT_RATE);
        Some(Nav::Move(dir))
    }
}

/// The stick's direction: the longer axis, once past [`STICK_PRESS`]; a held one stays until the
/// stick comes back under [`STICK_RELEASE`]. `gilrs` gives up as positive.
fn stick_dir(x: f32, y: f32, held: bool) -> Option<Dir> {
    let limit = if held { STICK_RELEASE } else { STICK_PRESS };
    if x.abs().max(y.abs()) < limit {
        return None;
    }
    Some(if x.abs() > y.abs() {
        if x > 0. { Dir::Right } else { Dir::Left }
    } else if y > 0. {
        Dir::Up
    } else {
        Dir::Down
    })
}

fn dpad_dir(button: Button) -> Option<Dir> {
    Some(match button {
        Button::DPadUp => Dir::Up,
        Button::DPadDown => Dir::Down,
        Button::DPadLeft => Dir::Left,
        Button::DPadRight => Dir::Right,
        _ => return None,
    })
}

/// The pressed button's navigation, but the D-pad's.
fn button_nav(button: Button) -> Option<Nav> {
    Some(match button {
        Button::South => Nav::Accept(true),
        Button::East => Nav::Back,
        Button::Start => Nav::Start,
        Button::LeftTrigger => Nav::Section(-1),
        Button::RightTrigger => Nav::Section(1),
        _ => return None,
    })
}

fn send(nav: Nav) {
    let _ = nav_channel().0.try_send(nav);
}

fn read() {
    let mut gilrs = match Gilrs::new() {
        Ok(gilrs) => gilrs,
        Err(gilrs::Error::NotImplemented(gilrs)) => gilrs,
        Err(error) => {
            *lock(&ERROR) = Some(prep::tr!(
                "não abriu o leitor de controles: {error}",
                "could not open the controller reader: {error}"
            ));
            return;
        }
    };
    let mut held = Held::default();
    loop {
        let wait = held
            .next
            .map(|at| at.saturating_duration_since(Instant::now()));
        let event = gilrs.next_event_blocking(wait);
        let now = Instant::now();
        let Some(event) = event else {
            if let Some(nav) = held.tick(now) {
                send(nav);
            }
            continue;
        };
        match event.event {
            EventType::ButtonPressed(button, _) => {
                if let Some(sender) = lock(&WAITING).take() {
                    let press = sdl_button(button).map_or(Press::Unknown, Press::Input);
                    let _ = sender.try_send(press);
                } else if let Some(dir) = dpad_dir(button) {
                    send(held.press_dpad(dir, now));
                } else if let Some(nav) = button_nav(button) {
                    send(nav);
                }
            }
            EventType::ButtonReleased(button, _) => {
                if let Some(dir) = dpad_dir(button) {
                    held.release_dpad(dir);
                } else if button == Button::South {
                    send(Nav::Accept(false));
                }
            }
            EventType::AxisChanged(axis, value, _) => {
                if let Some(nav) = held.stick(axis, value, now) {
                    send(nav);
                }
            }
            EventType::Disconnected => held = Held::default(),
            _ => {}
        }
    }
}

/// The focus shows (the theme's ring, a focused row's tint) only while the pad drives: a pad
/// event turns it on and the mouse moving turns it off, so a mouse user never sees it.
static VISIBLE: AtomicBool = AtomicBool::new(false);

pub fn visible() -> bool {
    VISIBLE.load(Ordering::Relaxed)
}

/// Turns the focus's look on or off; `true` when that changed it.
pub fn set_visible(on: bool) -> bool {
    VISIBLE.swap(on, Ordering::Relaxed) != on
}

thread_local! {
    /// The focus handle of each [`reveal`] row, by its id.
    static ROWS: RefCell<HashMap<SharedString, FocusHandle>> = RefCell::new(HashMap::new());
    /// Where the innermost row holding the focus is, in this frame.
    static FOCUSED: Cell<Option<Bounds<Pixels>>> = const { Cell::new(None) };
    /// A pad move is waiting for [`follow`].
    static FOLLOW: Cell<bool> = const { Cell::new(false) };
}

/// The room [`follow`] leaves between the focused row and the edge of the view.
const FOLLOW_MARGIN: f32 = 16.;

/// Wraps `child`, a row of a scrolling screen, so that [`follow`] can bring it into view while
/// the focus is inside it. The canvas notes the row's bounds as it is drawn; it is drawn before
/// the row's own content, so a row inside another one notes its bounds last and wins.
pub fn reveal(id: impl Into<SharedString>, child: impl IntoElement, cx: &mut App) -> Div {
    let handle = ROWS.with_borrow_mut(|rows| {
        rows.entry(id.into())
            .or_insert_with(|| cx.focus_handle())
            .clone()
    });
    let inside = handle.clone();
    // A plain block, like the rows' own containers, so the rows keep their spacing.
    div()
        .relative()
        .track_focus(&handle)
        .child(
            canvas(
                move |bounds, window, cx| {
                    if inside.contains_focused(window, cx) {
                        FOCUSED.set(Some(bounds));
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
        .child(child)
}

/// Whether the controller's focus is in the row [`reveal`] knows as `id`.
pub fn is_on(id: &str, window: &Window, cx: &App) -> bool {
    let handle = ROWS.with_borrow(|rows| rows.get(id).cloned());
    visible() && handle.is_some_and(|handle| handle.contains_focused(window, cx))
}

/// Forgets the last frame's focused row: called as the window starts drawing.
pub fn begin_frame() {
    FOCUSED.set(None);
}

/// Asks [`follow`] to bring the focused row into view in the next frame.
pub fn request_follow() {
    FOLLOW.set(true);
}

/// After a pad move, scrolls `scroll` just enough to show the row [`reveal`] noted; a row taller
/// than the view shows its top. Called from a canvas drawn after every row.
pub fn follow(scroll: &ScrollHandle, window: &mut Window) {
    if !FOLLOW.replace(false) {
        return;
    }
    let Some(row) = FOCUSED.get() else {
        return;
    };
    let view = scroll.bounds();
    let top = f32::from(view.top()) + FOLLOW_MARGIN;
    let bottom = f32::from(view.bottom()) - FOLLOW_MARGIN;
    let (row_top, row_bottom) = (f32::from(row.top()), f32::from(row.bottom()));
    let shift = if row_top < top {
        top - row_top
    } else if row_bottom > bottom {
        -(row_bottom - bottom).min(row_top - top)
    } else {
        return;
    };
    let mut offset = scroll.offset();
    let lowest = -f32::from(scroll.max_offset().y);
    offset.y = px((f32::from(offset.y) + shift).clamp(lowest, 0.));
    scroll.set_offset(offset);
    window.refresh();
}

/// `gilrs` button → SDL name. `gilrs` reads the same mapping database
/// as SDL (`gamecontrollerdb`) and gives its own names: `South` is `a`,
/// `LeftTrigger` is the shoulder (`leftshoulder`) and `LeftTrigger2` is the trigger
/// (`lefttrigger`). `C` and `Z` do not exist in SDL.
pub fn sdl_button(button: Button) -> Option<&'static str> {
    Some(match button {
        Button::South => "a",
        Button::East => "b",
        Button::West => "x",
        Button::North => "y",
        Button::LeftTrigger => "leftshoulder",
        Button::RightTrigger => "rightshoulder",
        Button::LeftTrigger2 => "lefttrigger",
        Button::RightTrigger2 => "righttrigger",
        Button::Select => "back",
        Button::Start => "start",
        Button::Mode => "guide",
        Button::LeftThumb => "leftstick",
        Button::RightThumb => "rightstick",
        Button::DPadUp => "dpup",
        Button::DPadDown => "dpdown",
        Button::DPadLeft => "dpleft",
        Button::DPadRight => "dpright",
        Button::C | Button::Z | Button::Unknown => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gilrs_names_become_sdl_names() {
        assert_eq!(sdl_button(Button::South), Some("a"));
        assert_eq!(sdl_button(Button::East), Some("b"));
        assert_eq!(sdl_button(Button::West), Some("x"));
        assert_eq!(sdl_button(Button::North), Some("y"));
        assert_eq!(sdl_button(Button::LeftTrigger), Some("leftshoulder"));
        assert_eq!(sdl_button(Button::LeftTrigger2), Some("lefttrigger"));
        assert_eq!(sdl_button(Button::RightTrigger2), Some("righttrigger"));
        assert_eq!(sdl_button(Button::Select), Some("back"));
        assert_eq!(sdl_button(Button::DPadUp), Some("dpup"));
        assert_eq!(sdl_button(Button::Unknown), None);
        assert_eq!(sdl_button(Button::C), None);
    }

    #[test]
    fn the_stick_needs_a_push_and_lets_go_late() {
        assert_eq!(stick_dir(0.5, 0., false), None);
        assert_eq!(stick_dir(0.7, 0.2, false), Some(Dir::Right));
        assert_eq!(stick_dir(-0.2, -0.9, false), Some(Dir::Down));
        assert_eq!(stick_dir(0.1, 0.8, false), Some(Dir::Up));
        // Held, it stays down to the release line.
        assert_eq!(stick_dir(0.4, 0., true), Some(Dir::Right));
        assert_eq!(stick_dir(0.3, 0., true), None);
    }

    #[test]
    fn a_held_direction_repeats() {
        let t0 = Instant::now();
        let mut held = Held::default();
        assert_eq!(held.press_dpad(Dir::Down, t0), Nav::Move(Dir::Down));
        assert_eq!(held.tick(t0 + REPEAT_DELAY / 2), None);
        let first = t0 + REPEAT_DELAY;
        assert_eq!(held.tick(first), Some(Nav::Move(Dir::Down)));
        assert_eq!(held.tick(first + REPEAT_RATE / 2), None);
        assert_eq!(held.tick(first + REPEAT_RATE), Some(Nav::Move(Dir::Down)));
        held.release_dpad(Dir::Down);
        assert_eq!(held.next, None);
        assert_eq!(held.tick(first + REPEAT_RATE * 4), None);
    }

    #[test]
    fn the_stick_moves_once_per_push() {
        let t0 = Instant::now();
        let mut held = Held::default();
        assert_eq!(
            held.stick(Axis::LeftStickY, -0.9, t0),
            Some(Nav::Move(Dir::Down))
        );
        // Still down: no new move until the repeat.
        assert_eq!(held.stick(Axis::LeftStickY, -0.8, t0), None);
        assert_eq!(held.stick(Axis::LeftStickY, 0., t0), None);
        assert_eq!(held.next, None);
        // A D-pad direction held under a released stick keeps repeating.
        held.press_dpad(Dir::Up, t0);
        held.stick(Axis::LeftStickX, 0.9, t0);
        held.stick(Axis::LeftStickX, 0., t0);
        assert!(held.next.is_some());
        assert_eq!(held.dir(), Some(Dir::Up));
    }

    #[test]
    fn every_default_pad_input_comes_from_gilrs() {
        let all = [
            Button::South,
            Button::East,
            Button::North,
            Button::West,
            Button::LeftTrigger,
            Button::LeftTrigger2,
            Button::RightTrigger,
            Button::RightTrigger2,
            Button::Select,
            Button::Start,
            Button::Mode,
            Button::LeftThumb,
            Button::RightThumb,
            Button::DPadUp,
            Button::DPadDown,
            Button::DPadLeft,
            Button::DPadRight,
        ];
        let names: Vec<_> = all.into_iter().filter_map(sdl_button).collect();
        for (_, _, pad, alt) in crate::settings::BUTTONS {
            for pad in [pad, alt].into_iter().filter(|name| !name.is_empty()) {
                assert!(names.contains(&pad), "{pad}");
            }
        }
    }
}
