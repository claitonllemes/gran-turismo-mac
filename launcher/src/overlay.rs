//! The installation's dialog in a window of its own over the launcher, so macOS blurs the real
//! screen behind it. GPUI draws a window into one Metal layer and cannot blur what is under an
//! element, but a window whose background is [`WindowBackgroundAppearance::Blurred`] gets an
//! `NSVisualEffectView` that blurs whatever is behind the window: here, the launcher itself.
//!
//! The overlay is borderless, as large as the launcher and its child window, so it stays over
//! it and moves with it. Its root is the same [`Launcher`] entity, so the state is one: the
//! launcher's render draws only the dialog when it renders for the overlay. The overlay covers
//! the launcher's edges and title bar, so the launcher cannot be resized while it is open; its
//! top strip still moves the launcher.
//!
//! What it costs: one more window while the dialog is open; the blur is the compositor's, with
//! nothing drawn per frame for it. If the overlay cannot open, the dialog falls back to being
//! drawn inside the launcher's window, over a plain dim.

use gpui::{
    AnyWindowHandle, AppContext, Context, InteractiveElement, MouseButton, ParentElement, Styled,
    Window, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions, div, px,
};
use gpui_component::Root;
use objc2::msg_send;
use objc2::runtime::{AnyObject, Bool, Sel};

use crate::app::{DRAG_H, Launcher};

/// The open overlay.
pub struct Overlay {
    handle: AnyWindowHandle,
    /// The launcher's window, to make way for the overlay and move it from the overlay's top
    /// strip.
    main: AnyWindowHandle,
    /// The launcher's `NSWindow`, kept as an address: AppKit keeps it alive with the window.
    main_ns: usize,
}

/// The overlay's own state in [`Launcher`].
#[derive(Default)]
pub struct State {
    pub open: Option<Overlay>,
    /// Opening, between the request and the window being there.
    pending: bool,
    /// The overlay failed to open once: the dialog stays in the launcher's window from then on.
    failed: bool,
}

impl State {
    /// Whether `window` is the overlay.
    pub fn is(&self, window: &Window) -> bool {
        self.open
            .as_ref()
            .is_some_and(|overlay| overlay.handle == window.window_handle())
    }

    /// Whether the dialog is drawn in the overlay, and so not in the launcher's window.
    pub fn shows_dialog(&self) -> bool {
        self.open.is_some() || (self.pending && !self.failed)
    }
}

/// Opens the overlay over `window`, the launcher's, unless it is open or opening.
pub fn show(this: &mut Launcher, window: &mut Window, cx: &mut Context<Launcher>) {
    let state = &mut this.overlay;
    if state.open.is_some() || state.pending || state.failed {
        return;
    }
    let Some(main_ns) = ns_window(window) else {
        state.failed = true;
        return;
    };
    state.pending = true;
    let main = window.window_handle();
    let bounds = window.bounds();
    let focus = this.prepare_screen.focus();
    cx.spawn(async move |this, cx| {
        let Some(launcher) = this.upgrade() else {
            return;
        };
        let opened = cx.update(|cx| {
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: None,
                    focus: true,
                    show: true,
                    kind: WindowKind::Normal,
                    is_movable: false,
                    is_resizable: false,
                    is_minimizable: false,
                    window_background: WindowBackgroundAppearance::Blurred,
                    app_id: Some("com.github.claitonllemes.gt4".into()),
                    ..Default::default()
                },
                |window, cx| {
                    // Root paints nothing of its own here: the blur shows through.
                    cx.new(|cx| Root::new(launcher, window, cx).bg(gpui::transparent_black()))
                },
            )
        });
        let handle = match opened {
            Ok(handle) => handle,
            Err(error) => {
                log::warn!("the installation overlay did not open: {error:#}");
                let _ = this.update(cx, |this, cx| {
                    this.overlay.pending = false;
                    this.overlay.failed = true;
                    cx.notify();
                });
                return;
            }
        };
        let handle: AnyWindowHandle = handle.into();
        let _ = handle.update(cx, |_, window, cx| {
            if let Some(child) = ns_window(window) {
                attach(main_ns, child);
            }
            if let Some(focus) = &focus {
                window.focus(focus, cx);
            }
        });
        let _ = this.update(cx, |this, cx| {
            this.overlay.pending = false;
            this.overlay.open = Some(Overlay {
                handle,
                main,
                main_ns,
            });
            // Closed while it was opening.
            if !this.prepare_screen.open {
                hide(this, cx);
            }
            cx.notify();
        });
    })
    .detach();
}

/// Closes the overlay, if open, and gives the keyboard back to the launcher's window.
pub fn hide(this: &mut Launcher, cx: &mut Context<Launcher>) {
    let Some(overlay) = this.overlay.open.take() else {
        return;
    };
    cx.spawn(async move |_, cx| {
        let _ = overlay.handle.update(cx, |_, window, _| {
            if let Some(child) = ns_window(window) {
                detach(overlay.main_ns, child);
            }
            window.remove_window();
        });
        let _ = overlay
            .main
            .update(cx, |_, window, _| window.activate_window());
    })
    .detach();
    cx.notify();
}

/// The overlay's content: the dialog over a light dim, and the strip along the top that moves
/// the launcher (and the overlay with it).
pub fn render(this: &Launcher, dialog: Option<gpui::AnyElement>) -> gpui::Div {
    let main_ns = this.overlay.open.as_ref().map(|overlay| overlay.main_ns);
    div().relative().size_full().children(dialog).child(
        div()
            .id("overlay-drag")
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(DRAG_H))
            .on_mouse_down(MouseButton::Left, move |_, _, _| {
                if let Some(main) = main_ns {
                    drag(main);
                }
            }),
    )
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

/// Makes the overlay the launcher's child, above it, with the launcher's corners and no shadow
/// of its own.
fn attach(main: usize, child: usize) {
    let (main, child) = (main as *mut AnyObject, child as *mut AnyObject);
    // SAFETY: both are live NSWindows of this app, on the main thread. `_cornerRadius` is
    // AppKit's own, asked only when the window answers it.
    unsafe {
        // NSWindowAbove.
        let _: () = msg_send![main, addChildWindow: child, ordered: 1isize];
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

fn detach(main: usize, child: usize) {
    // SAFETY: as in `attach`.
    unsafe {
        let _: () = msg_send![main as *mut AnyObject, removeChildWindow: child as *mut AnyObject];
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
