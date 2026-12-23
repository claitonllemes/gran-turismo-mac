//! The dialogs (the installation's, and What's new) in a window of their own over the launcher, so
//! macOS blurs the real screen behind them. GPUI draws a window into one Metal layer and cannot
//! blur what is under an element (nor can gpui-component, whose sheet and dialog only dim),
//! but a window whose background is [`WindowBackgroundAppearance::Blurred`] gets an
//! `NSVisualEffectView` that blurs whatever is behind the window: here, the launcher itself.
//!
//! The overlay is one window, made once, hidden, a moment after the launcher opens
//! ([`prepare`]) and kept: making a window stops the launcher for about 30 ms, and its blur
//! exists only some milliseconds later, both too slow for a click (#398). Showing it is putting
//! it in place, over the launcher and as large; hiding it is taking it off the screen again.
//!
//! Its root is a view of its own ([`Content`]), which draws the launcher's open dialog. So an
//! animation in the dialog redraws the overlay alone, and one in the launcher does not start
//! over in the overlay (#392). The blur is pure, with no dim, tint or saturation over it
//! ([`soften_blur`]), and light; Core Animation grows it from none and takes it back to none
//! ([`blur_to`]), so the screen goes gradually from sharp to blurred, never through more blur
//! (#393). The dialog comes in and leaves with [`motion`], from wherever it is.
//!
//! The overlay is borderless and, while shown, the launcher's child window, so it stays over it
//! and moves with it. It covers the launcher's edges and title bar, but its top strip still moves
//! the launcher, and macOS resizes a window dragged to or from a tiled place, so the overlay
//! follows the launcher's size ([`follow`], #391).
//!
//! If the overlay cannot be made, the dialogs are drawn inside the launcher's window, over a
//! plain dim.

use gpui::{
    Animation, AnimationExt, AnyElement, AnyWindowHandle, AppContext, AsyncApp, Context, Entity,
    InteractiveElement, IntoElement, MouseButton, ParentElement, Render, Styled, Subscription,
    WeakEntity, Window, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions, div,
    ease_out_quint, px,
};
use gpui_component::Root;
use objc2::msg_send;
use objc2::runtime::{AnyObject, Bool, Sel};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use crate::app::{DRAG_H, Launcher};
use objc2_foundation::{NSRect, NSString};

/// How much the overlay blurs the launcher behind it, in points, with no colour added: a
/// discreet blur that keeps the screen readable behind the dialog. The window-background
/// material of `NSVisualEffectView` blurs by 30, which wipes the screen out, and has no public
/// setting for it: [`soften_blur`] sets the radius on the `gaussianBlur` filter of its backdrop
/// layer, the same layer whose saturation filter GPUI already strips.
const BLUR_RADIUS: f64 = 4.;
/// Where Core Animation finds that radius in the backdrop layer.
const BLUR_PATH: &str = "filters.gaussianBlur.inputRadius";

/// How long the blur takes to grow from none to [`BLUR_RADIUS`]: longer than the dialog takes to
/// come in, so it is seen coming in behind it.
const BLUR_IN: Duration = Duration::from_millis(400);
/// How long a closed dialog and its blur take to leave.
const LEAVE: Duration = Duration::from_millis(220);
/// From the dialog having left to the overlay leaving the screen: time for a last, empty frame,
/// so the next dialog does not open over a picture of this one.
const LAST_FRAME: Duration = Duration::from_millis(50);

/// How long after the launcher the overlay is made.
const PREPARE: Duration = Duration::from_secs(1);
/// How often the new overlay, still invisible, looks for its blur (it took 6 to 12 ms to exist),
/// and how many times before the blur is left as macOS draws it.
const BLUR_POLL: Duration = Duration::from_millis(4);
const BLUR_POLLS: usize = 75;

/// Core Graphics' colour, only as the type of `-[CALayer setBackgroundColor:]`'s argument, so
/// objc2's check of the message's types passes (a nil object fails it and aborts).
#[repr(C)]
struct CGColor {
    _private: [u8; 0],
}

// SAFETY: a `CGColorRef` is a pointer to the opaque `struct CGColor`.
unsafe impl objc2::encode::RefEncode for CGColor {
    const ENCODING_REF: objc2::encode::Encoding =
        objc2::encode::Encoding::Pointer(&objc2::encode::Encoding::Struct("CGColor", &[]));
}

/// What the overlay is doing.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Hidden,
    Shown,
    /// The dialog was closed and is on its way out: only its picture is still there.
    Leaving,
}

/// The overlay's own state in [`Launcher`].
pub struct State {
    /// The launcher's own window.
    main: AnyWindowHandle,
    /// The overlay's window, once made.
    window: Option<AnyWindowHandle>,
    making: bool,
    /// The overlay could not be made: the dialogs stay in the launcher's window.
    failed: bool,
    phase: Phase,
    /// The overlay has drawn on the screen since it was last hidden. Until then the dialog waits:
    /// it took some 40 ms, which its way in would spend unseen.
    seen: bool,
    /// Counts the openings and closings: what was started for an earlier one gives up.
    turn: usize,
    /// How far in the dialog is, from 0 to 1, as last drawn, and as it was when `turn` began.
    at: Rc<Cell<f32>>,
    from: f32,
}

impl State {
    pub fn new(main: AnyWindowHandle) -> State {
        State {
            main,
            window: None,
            making: false,
            failed: false,
            phase: Phase::Hidden,
            seen: false,
            turn: 0,
            at: Rc::default(),
            from: 0.,
        }
    }

    /// Whether the dialogs are drawn in the overlay, and so not in the launcher's window.
    pub fn draws_dialogs(&self) -> bool {
        !self.failed
    }

    /// Whether a dialog is over the launcher, or still leaving.
    pub fn is_up(&self) -> bool {
        self.phase != Phase::Hidden
    }

    /// Whether the dialog was closed and is only leaving: it takes no more input.
    pub fn leaving(&self) -> bool {
        self.phase == Phase::Leaving
    }

    /// Starts the next opening or closing, from where the dialog is.
    fn turn(&mut self, phase: Phase) -> usize {
        self.phase = phase;
        self.from = self.at.get();
        self.turn += 1;
        self.turn
    }
}

/// The overlay's root: the launcher's open dialog, straight over the blur, and the strip along
/// the top that moves the launcher (and the overlay with it).
struct Content {
    launcher: Entity<Launcher>,
    _launcher_changes: Subscription,
}

impl Render for Content {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = div().relative().size_full();
        let (dialog, main) = self.launcher.update(cx, |launcher, cx| {
            let main = launcher.overlay.main;
            if launcher.overlay.phase == Phase::Shown && !launcher.overlay.seen {
                launcher.overlay.seen = on_screen(window);
                if !launcher.overlay.seen {
                    window.request_animation_frame();
                }
            }
            let up = launcher.overlay.is_up();
            (up.then(|| launcher.overlay_dialog(window, cx)), main)
        });
        let Some(dialog) = dialog else {
            return root;
        };
        root.child(dialog).child(
            div()
                .id("overlay-drag")
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(px(DRAG_H))
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    if let Ok(Some(main)) = main.update(cx, |_, window, _| ns_window(window)) {
                        drag(main);
                    }
                }),
        )
    }
}

/// Makes the overlay a moment after the launcher opens, so the first dialog finds it there.
pub fn prepare(cx: &mut Context<Launcher>) {
    cx.spawn(async move |this, cx| {
        cx.background_executor().timer(PREPARE).await;
        make(&this, cx).await;
    })
    .detach();
}

/// Makes the overlay's window, unless it is there or being made, and shows it if a dialog was
/// opened meanwhile.
async fn make(this: &WeakEntity<Launcher>, cx: &mut AsyncApp) {
    let Some(launcher) = this.upgrade() else {
        return;
    };
    let main = this.update(cx, |this, _| {
        let state = &mut this.overlay;
        if state.window.is_some() || state.making || state.failed {
            return None;
        }
        state.making = true;
        Some(state.main)
    });
    let Ok(Some(main)) = main else {
        return;
    };
    let window = open_window(launcher, main, cx).await;
    let _ = this.update(cx, |this, cx| {
        let state = &mut this.overlay;
        state.making = false;
        state.failed = window.is_none();
        // Then a dialog opened meanwhile is drawn in the launcher's window, and waits for nothing.
        state.seen |= state.failed;
        state.window = window;
        if state.phase == Phase::Shown {
            reveal(this, cx);
        }
        cx.notify();
    });
}

/// The overlay's window, invisible until its blur is there and softened, then off the screen.
async fn open_window(
    launcher: Entity<Launcher>,
    main: AnyWindowHandle,
    cx: &mut AsyncApp,
) -> Option<AnyWindowHandle> {
    let (main_ns, bounds) = main
        .update(cx, |_, window, _| {
            Some((ns_window(window)?, window.bounds()))
        })
        .ok()??;
    let opened = cx.update(|cx| {
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: None,
                focus: false,
                show: false,
                kind: WindowKind::Normal,
                is_movable: false,
                is_resizable: false,
                is_minimizable: false,
                window_background: WindowBackgroundAppearance::Blurred,
                app_id: Some("com.github.claitonllemes.gt4".into()),
                // GPUI draws a window without the keyboard at 30 fps, and a closed dialog leaves
                // without it.
                inactive_frame_interval: None,
                ..Default::default()
            },
            |window, cx| {
                let content = cx.new(|cx| Content {
                    _launcher_changes: cx.observe(&launcher, |_, launcher, cx| {
                        if launcher.read(cx).overlay.is_up() {
                            cx.notify();
                        }
                    }),
                    launcher,
                });
                // Root paints nothing of its own here: the blur shows through.
                cx.new(|cx| Root::new(content, window, cx).bg(gpui::transparent_black()))
            },
        )
    });
    let handle: AnyWindowHandle = match opened {
        Ok(handle) => handle.into(),
        Err(error) => {
            log::warn!("the dialogs' overlay did not open: {error:#}");
            return None;
        }
    };
    let child = handle
        .update(cx, |_, window, _| ns_window(window))
        .ok()
        .flatten()?;
    // The blur's layer only exists once the window is on the screen and has drawn.
    set_alpha(child, 0.);
    set_ignores_mouse(child, true);
    shape(main_ns, child);
    attach(main_ns, child);
    let mut softened = None;
    for _ in 0..BLUR_POLLS {
        cx.background_executor().timer(BLUR_POLL).await;
        softened = soften_blur(child);
        if softened.is_some() {
            break;
        }
    }
    log::info!(
        "dialog overlay blur: {}",
        softened
            .as_deref()
            .unwrap_or("no gaussianBlur filter found, left as macOS draws it")
    );
    detach(main_ns, child);
    set_alpha(child, 1.);
    Some(handle)
}

/// Shows the overlay with the dialog that is now open, over the launcher.
pub fn show(this: &mut Launcher, cx: &mut Context<Launcher>) {
    if this.overlay.phase == Phase::Shown {
        return;
    }
    // Drawn in the launcher's window, a dialog has nothing to wait for.
    this.overlay.seen = this.overlay.leaving() || this.overlay.failed;
    this.overlay.turn(Phase::Shown);
    if this.overlay.window.is_some() {
        reveal(this, cx);
    } else if !this.overlay.failed {
        // Opened before the overlay was there: it shows once made.
        cx.spawn(async move |this, cx| make(&this, cx).await)
            .detach();
    }
    cx.notify();
}

/// Puts the overlay's window over the launcher, with the keyboard, and grows its blur.
fn reveal(this: &Launcher, cx: &mut Context<Launcher>) {
    let state = &this.overlay;
    let (main, turn) = (state.main, state.turn);
    let Some(overlay) = state.window else {
        return;
    };
    let focus = if this.updates.is_open() {
        this.updates.focus()
    } else {
        this.prepare_screen.focus()
    };
    cx.spawn(async move |this, cx| {
        let main = main.update(cx, |_, window, _| ns_window(window));
        let child = overlay.update(cx, |_, window, cx| {
            if let Some(focus) = &focus {
                window.focus(focus, cx);
            }
            ns_window(window)
        });
        let (Ok(Some(main)), Ok(Some(child))) = (main, child) else {
            return;
        };
        let current = this.update(cx, |this, cx| {
            (this.overlay.turn == turn).then(|| cx.reduce_motion())
        });
        let Ok(Some(still)) = current else {
            return;
        };
        // Outside of any update: AppKit tells GPUI about the new size, and that the window is
        // the active one, before it returns.
        match_frame(main, child);
        set_ignores_mouse(child, false);
        attach(main, child);
        make_key(child);
        // macOS may have made the blur's filters again, at its own radius.
        soften_blur(child);
        blur_to(
            child,
            BLUR_RADIUS,
            if still { Duration::ZERO } else { BLUR_IN },
        );
    })
    .detach();
}

/// Gives the overlay, while shown, the launcher's place and size: a child window moves with its
/// parent but keeps its own size (#391). Called each time the launcher's window changes.
pub fn follow(this: &Launcher, cx: &mut Context<Launcher>) {
    let (Some(overlay), true) = (this.overlay.window, this.overlay.is_up()) else {
        return;
    };
    let main = this.overlay.main;
    cx.spawn(async move |_, cx| {
        let main = main.update(cx, |_, window, _| ns_window(window));
        let child = overlay.update(cx, |_, window, _| ns_window(window));
        // Outside of any update, as in `reveal`.
        if let (Ok(Some(main)), Ok(Some(child))) = (main, child) {
            match_frame(main, child);
        }
    })
    .detach();
}

/// Closes the open dialog: it leaves with the blur, and the launcher has the mouse and the
/// keyboard back at once.
pub fn hide(this: &mut Launcher, cx: &mut Context<Launcher>) {
    if this.overlay.phase != Phase::Shown {
        return;
    }
    let turn = this.overlay.turn(Phase::Leaving);
    let Some(overlay) = this.overlay.window else {
        // Drawn in the launcher's window, or closed before the overlay was there.
        finish(this);
        cx.notify();
        return;
    };
    let main = this.overlay.main;
    let leave = if cx.reduce_motion() {
        Duration::ZERO
    } else {
        LEAVE
    };
    cx.spawn(async move |this, cx| {
        let main = main.update(cx, |_, window, _| ns_window(window));
        let child = overlay.update(cx, |_, window, _| ns_window(window));
        let (Ok(Some(main)), Ok(Some(child))) = (main, child) else {
            return;
        };
        set_ignores_mouse(child, true);
        make_key(main);
        blur_to(child, 0., leave);
        cx.background_executor().timer(leave).await;
        let left = this.update(cx, |this, cx| {
            let left = this.overlay.turn == turn;
            if left {
                // Still up, so the overlay draws itself empty.
                clear(this);
                cx.notify();
            }
            left
        });
        if !matches!(left, Ok(true)) {
            return;
        }
        cx.background_executor().timer(LAST_FRAME).await;
        let left = this.update(cx, |this, _| {
            let left = this.overlay.turn == turn;
            if left {
                finish(this);
            }
            left
        });
        if matches!(left, Ok(true)) {
            detach(main, child);
        }
    })
    .detach();
    cx.notify();
}

/// Ends a dialog that is still leaving, before another opens in its place.
pub fn settle(this: &mut Launcher) {
    if this.overlay.leaving() {
        clear(this);
        this.overlay.at.set(0.);
    }
}

/// Forgets the dialog that was open.
fn clear(this: &mut Launcher) {
    this.prepare_screen.open = false;
    this.updates.forget();
}

fn finish(this: &mut Launcher) {
    clear(this);
    this.overlay.phase = Phase::Hidden;
    this.overlay.at.set(0.);
}

/// Moves a dialog in, over `enter`, and out again once it is closed: `place` puts it where it is
/// when it is that far in, from 0 (gone) to 1 (there).
pub fn motion<E: IntoElement + 'static>(
    this: &Launcher,
    dialog: E,
    enter: Duration,
    place: impl Fn(E, f32) -> E + 'static,
) -> AnyElement {
    let state = &this.overlay;
    let (from, at) = (state.from, state.at.clone());
    if !state.seen {
        return place(dialog, from).into_any_element();
    }
    let (to, time) = if state.leaving() {
        (0., LEAVE)
    } else {
        (1., enter)
    };
    dialog
        .with_animation(
            ("dialog-motion", state.turn),
            Animation::new(time).with_easing(ease_out_quint()),
            move |dialog, delta| {
                let now = from + (to - from) * delta;
                at.set(now);
                place(dialog, now)
            },
        )
        .into_any_element()
}

/// What a dialog sits on, over the whole window: a click on it closes the dialog. Over the
/// overlay's blur nothing is added, the blur alone; drawn in the launcher's own window, where
/// nothing blurs, a dim sets the dialog apart.
pub fn backdrop(
    this: &Launcher,
    dialog: AnyElement,
    close: fn(&mut Launcher, &mut Context<Launcher>),
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let dim = if this.overlay.draws_dialogs() {
        0.
    } else {
        0.28
    };
    div()
        .id("dialog-backdrop")
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(gpui::hsla(0., 0., 0.08, dim))
        .occlude()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, _, cx| close(this, cx)),
        )
        .child(dialog)
        .into_any_element()
}

/// The `NSWindow` of a GPUI window, through its view.
fn ns_window(window: &Window) -> Option<usize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = HasWindowHandle::window_handle(window).ok()?;
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return None;
    };
    let view = appkit.ns_view.as_ptr().cast::<AnyObject>();
    // SAFETY: a live NSView of a GPUI window, on the main thread.
    let ns_window: *mut AnyObject = unsafe { msg_send![view, window] };
    (!ns_window.is_null()).then_some(ns_window as usize)
}

/// Gives the overlay the launcher's corners and no shadow of its own, and lets it over a launcher
/// in full screen.
fn shape(main: usize, child: usize) {
    let (main, child) = (main as *mut AnyObject, child as *mut AnyObject);
    // SAFETY: both are live NSWindows of this app, on the main thread. `_cornerRadius` is
    // AppKit's own, asked only when the window answers it.
    unsafe {
        // NSWindowCollectionBehaviorFullScreenAuxiliary.
        let _: () = msg_send![child, setCollectionBehavior: 1usize << 8];
        let _: () = msg_send![child, setHasShadow: Bool::NO];
        let radius_sel = Sel::register(c"_cornerRadius");
        let answers: Bool = msg_send![main, respondsToSelector: radius_sel];
        let radius: f64 = if answers.as_bool() {
            msg_send![main, _cornerRadius]
        } else {
            16.
        };
        let content: *mut AnyObject = msg_send![child, contentView];
        if content.is_null() {
            return;
        }
        let _: () = msg_send![content, setWantsLayer: Bool::YES];
        let layer: *mut AnyObject = msg_send![content, layer];
        if !layer.is_null() {
            let _: () = msg_send![layer, setCornerRadius: radius];
            let _: () = msg_send![layer, setMasksToBounds: Bool::YES];
        }
    }
}

/// Puts the overlay on the screen as the launcher's child, above it.
fn attach(main: usize, child: usize) {
    // SAFETY: both are live NSWindows of this app, on the main thread.
    unsafe {
        // NSWindowAbove.
        let _: () = msg_send![
            main as *mut AnyObject,
            addChildWindow: child as *mut AnyObject,
            ordered: 1isize
        ];
    }
}

/// Takes the overlay off the screen.
fn detach(main: usize, child: usize) {
    let (main, child) = (main as *mut AnyObject, child as *mut AnyObject);
    // SAFETY: as in `attach`.
    unsafe {
        let _: () = msg_send![main, removeChildWindow: child];
        let _: () = msg_send![child, orderOut: std::ptr::null::<AnyObject>()];
    }
}

/// Gives a window the keyboard.
fn make_key(window: usize) {
    // SAFETY: a live NSWindow of this app, on the main thread.
    unsafe {
        let _: () = msg_send![window as *mut AnyObject, makeKeyWindow];
    }
}

/// Whether AppKit has any of a window on the screen.
fn on_screen(window: &Window) -> bool {
    let Some(window) = ns_window(window) else {
        return false;
    };
    // SAFETY: a live NSWindow of this app, on the main thread.
    let state: usize = unsafe { msg_send![window as *mut AnyObject, occlusionState] };
    // NSWindowOcclusionStateVisible.
    state & 2 != 0
}

/// Lets the mouse through the overlay, to the launcher.
fn set_ignores_mouse(window: usize, ignores: bool) {
    // SAFETY: a live NSWindow of this app, on the main thread.
    unsafe {
        let _: () = msg_send![window as *mut AnyObject, setIgnoresMouseEvents: Bool::new(ignores)];
    }
}

/// How visible a window is, from 0 to 1.
fn set_alpha(window: usize, alpha: f64) {
    // SAFETY: a live NSWindow of this app, on the main thread.
    unsafe {
        let _: () = msg_send![window as *mut AnyObject, setAlphaValue: alpha];
    }
}

/// Takes the overlay's softened blur from what it is now to `radius`. Core Animation runs it;
/// nothing is redrawn for it.
fn blur_to(window: usize, radius: f64, time: Duration) {
    // SAFETY: a live NSWindow of this app, on the main thread; the blur's layer is checked, and
    // the radius of a filter it does not have is not set.
    unsafe {
        let content: *mut AnyObject = msg_send![window as *mut AnyObject, contentView];
        if content.is_null() {
            return;
        }
        let root: *mut AnyObject = msg_send![content, layer];
        let Some(backdrop) = find_layer(root, "CABackdropLayer", 0) else {
            return;
        };
        let path = NSString::from_str(BLUR_PATH);
        // As it is on the screen now, halfway through a change too.
        let shown: *mut AnyObject = msg_send![backdrop, presentationLayer];
        let layer = if shown.is_null() { backdrop } else { shown };
        let from: *mut AnyObject = msg_send![layer, valueForKeyPath: &*path];
        if from.is_null() {
            return;
        }
        let to: *mut AnyObject = msg_send![objc2::class!(NSNumber), numberWithDouble: radius];
        let _: () = msg_send![backdrop, setValue: to, forKeyPath: &*path];
        let key = NSString::from_str("blur");
        if time.is_zero() {
            let _: () = msg_send![backdrop, removeAnimationForKey: &*key];
            return;
        }
        let change: *mut AnyObject =
            msg_send![objc2::class!(CABasicAnimation), animationWithKeyPath: &*path];
        let ease: *mut AnyObject = msg_send![
            objc2::class!(CAMediaTimingFunction),
            functionWithName: &*NSString::from_str("easeOut")
        ];
        let _: () = msg_send![change, setFromValue: from];
        let _: () = msg_send![change, setToValue: to];
        let _: () = msg_send![change, setDuration: time.as_secs_f64()];
        let _: () = msg_send![change, setTimingFunction: ease];
        let _: () = msg_send![backdrop, addAnimation: change, forKey: &*key];
    }
}

/// Sets the overlay's frame to the launcher's, when they differ.
fn match_frame(main: usize, child: usize) {
    let (main, child) = (main as *mut AnyObject, child as *mut AnyObject);
    // SAFETY: both are live NSWindows of this app, on the main thread.
    unsafe {
        let wanted: NSRect = msg_send![main, frame];
        let frame: NSRect = msg_send![child, frame];
        if frame != wanted {
            let _: () = msg_send![child, setFrame: wanted, display: Bool::YES];
        }
    }
}

/// Moves the launcher with the mouse, from a mouse-down on the overlay's top strip.
fn drag(main: usize) {
    // SAFETY: on the main thread, inside the mouse-down that AppKit is dispatching.
    unsafe {
        let app: *mut AnyObject = msg_send![objc2::class!(NSApplication), sharedApplication];
        let event: *mut AnyObject = msg_send![app, currentEvent];
        if !event.is_null() {
            let _: () = msg_send![main as *mut AnyObject, performWindowDragWithEvent: event];
        }
    }
}

/// Makes the overlay's backdrop a pure blur, still of none ([`blur_to`] grows it): the
/// `gaussianBlur` filter of the backdrop layer under its `NSVisualEffectView` gets no radius and
/// stays its only filter (the material's colour filters go), and the layers beside the backdrop,
/// the material's tint and fill, are hidden. Returns what it changed, for the log, or `None` when there is no such
/// filter (yet, or in another macOS), which leaves the blur as macOS draws it.
fn soften_blur(child: usize) -> Option<String> {
    // SAFETY: a live NSWindow of this app, on the main thread; every object is checked for nil,
    // and `name` is asked only of filters that answer it.
    unsafe {
        let content: *mut AnyObject = msg_send![child as *mut AnyObject, contentView];
        if content.is_null() {
            return None;
        }
        let root: *mut AnyObject = msg_send![content, layer];
        let backdrop = find_layer(root, "CABackdropLayer", 0)?;
        let filters: *mut AnyObject = msg_send![backdrop, filters];
        if filters.is_null() {
            return None;
        }
        let blur_name = NSString::from_str("gaussianBlur");
        let radius_key = NSString::from_str("inputRadius");
        let name_sel = Sel::register(c"name");
        let count: usize = msg_send![filters, count];
        let mut blur = None;
        let mut dropped = Vec::new();
        for i in 0..count {
            let filter: *mut AnyObject = msg_send![filters, objectAtIndex: i];
            let answers: Bool = msg_send![filter, respondsToSelector: name_sel];
            let name: *mut AnyObject = if answers.as_bool() {
                msg_send![filter, name]
            } else {
                std::ptr::null_mut()
            };
            let is_blur: bool = !name.is_null() && {
                let hit: Bool = msg_send![name, isEqualToString: &*blur_name];
                hit.as_bool()
            };
            if is_blur && blur.is_none() {
                blur = Some(filter);
            } else {
                dropped.push(describe(name));
            }
        }
        let filter = blur?;
        let old: *mut AnyObject = msg_send![filter, valueForKey: &*radius_key];
        let before: f64 = if old.is_null() {
            0.
        } else {
            msg_send![old, doubleValue]
        };
        let radius: *mut AnyObject = msg_send![objc2::class!(NSNumber), numberWithDouble: 0f64];
        let _: () = msg_send![filter, setValue: radius, forKey: &*radius_key];
        // A layer copies its filters: set them again, the blur alone, so the change takes.
        let only: *mut AnyObject = msg_send![objc2::class!(NSArray), arrayWithObject: filter];
        let _: () = msg_send![backdrop, setFilters: only];
        // macOS reads what is behind at a fraction of its size, which its strong blur hides and a
        // light one shows as blocks and a dark rim: read it whole.
        let scale_sel = Sel::register(c"setScale:");
        let answers: Bool = msg_send![backdrop, respondsToSelector: scale_sel];
        let mut scale_before = 1.;
        if answers.as_bool() {
            scale_before = msg_send![backdrop, scale];
            let _: () = msg_send![backdrop, setScale: 1f64];
        }
        let _: () = msg_send![backdrop, setBackgroundColor: std::ptr::null::<CGColor>()];

        // The material's tint and fill sit beside the backdrop.
        let mut hidden = Vec::new();
        let parent: *mut AnyObject = msg_send![backdrop, superlayer];
        if !parent.is_null() {
            let siblings: *mut AnyObject = msg_send![parent, sublayers];
            let count: usize = if siblings.is_null() {
                0
            } else {
                msg_send![siblings, count]
            };
            for i in 0..count {
                let layer: *mut AnyObject = msg_send![siblings, objectAtIndex: i];
                if layer == backdrop {
                    continue;
                }
                let _: () = msg_send![layer, setHidden: Bool::YES];
                let class: *mut AnyObject = msg_send![layer, className];
                hidden.push(describe(class));
            }
            let _: () = msg_send![parent, setBackgroundColor: std::ptr::null::<CGColor>()];
        }
        Some(format!(
            "radius {before} -> 0; scale {scale_before} -> 1; filters dropped: [{}]; layers hidden: [{}]",
            dropped.join(", "),
            hidden.join(", ")
        ))
    }
}

/// An NSString's text, for the log.
unsafe fn describe(string: *mut AnyObject) -> String {
    if string.is_null() {
        return "?".into();
    }
    // SAFETY: an NSString, on the main thread; UTF8String lives as long as the string.
    unsafe {
        let utf8: *const std::ffi::c_char = msg_send![string, UTF8String];
        if utf8.is_null() {
            return "?".into();
        }
        std::ffi::CStr::from_ptr(utf8)
            .to_string_lossy()
            .into_owned()
    }
}

/// The first layer of class `class` in `layer`'s tree, depth first, a few levels down at most.
unsafe fn find_layer(layer: *mut AnyObject, class: &str, depth: usize) -> Option<*mut AnyObject> {
    if layer.is_null() || depth > 8 {
        return None;
    }
    // SAFETY: as in `soften_blur`.
    unsafe {
        let name: *mut AnyObject = msg_send![layer, className];
        let wanted = NSString::from_str(class);
        let hit: Bool = msg_send![name, isEqualToString: &*wanted];
        if hit.as_bool() {
            return Some(layer);
        }
        let sublayers: *mut AnyObject = msg_send![layer, sublayers];
        if sublayers.is_null() {
            return None;
        }
        let count: usize = msg_send![sublayers, count];
        (0..count).find_map(|i| {
            let sublayer: *mut AnyObject = msg_send![sublayers, objectAtIndex: i];
            find_layer(sublayer, class, depth + 1)
        })
    }
}
