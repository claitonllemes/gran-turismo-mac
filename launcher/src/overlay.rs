//! A dialog (the installation's, or What's new) in a window of its own over the launcher, so macOS blurs the real
//! screen behind it. GPUI draws a window into one Metal layer and cannot blur what is under an
//! element, but a window whose background is [`WindowBackgroundAppearance::Blurred`] gets an
//! `NSVisualEffectView` that blurs whatever is behind the window: here, the launcher itself.
//!
//! The blur is pure: no dim, tint or saturation over it ([`soften_blur`]). macOS makes it strong
//! and it can only be softened once it exists, so the overlay opens invisible, and shows once
//! that is done ([`fade_in`], #393): the screen goes gradually from sharp to blurred, never
//! through more blur.
//!
//! The overlay is borderless, as large as the launcher and its child window, so it stays over
//! it and moves with it. Its root is the same [`Launcher`] entity, so the state is one: the
//! launcher's render draws only the dialog when it renders for the overlay. The overlay covers
//! the launcher's edges and title bar, but its top strip still moves the launcher, and macOS
//! resizes a window dragged to or from a tiled place, so the overlay follows the launcher's size
//! ([`follow`]).
//!
//! What it costs: one more window while the dialog is open; the blur is the compositor's, with
//! nothing drawn per frame for it. If the overlay cannot open, the dialog falls back to being
//! drawn inside the launcher's window, over a plain dim.

use gpui::{
    AnyWindowHandle, AppContext, Context, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Styled, Window, WindowBackgroundAppearance, WindowBounds, WindowKind,
    WindowOptions, div, px,
};
use gpui_component::Root;
use objc2::msg_send;
use objc2::runtime::{AnyObject, Bool, Sel};

use crate::app::{DRAG_H, Launcher};
use objc2_foundation::{NSRect, NSString};
use std::time::Duration;

/// How much the overlay blurs the launcher behind it, in points, with no colour added: a
/// discreet blur that keeps the screen readable behind the dialog. The window-background
/// material of `NSVisualEffectView` blurs by 30, which wipes the screen out, and has no public
/// setting for it: [`soften_blur`] sets the radius on the `gaussianBlur` filter of its backdrop
/// layer, the same layer whose saturation filter GPUI already strips.
const BLUR_RADIUS: f64 = 4.;

/// How long the dialog takes to fade in, in seconds, and the blur to grow from none to
/// [`BLUR_RADIUS`]: longer, so the blur is seen coming in behind the dialog.
const FADE_IN: f64 = 0.15;
const BLUR_IN: f64 = 0.4;
/// How often the overlay looks for its blur while still invisible (it took 6 to 12 ms to exist),
/// and how many times before it shows with the blur as macOS draws it.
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

/// The open overlay.
pub struct Overlay {
    handle: AnyWindowHandle,
    /// The launcher's `NSWindow`, kept as an address: AppKit keeps it alive with the window.
    main_ns: usize,
}

/// The overlay's own state in [`Launcher`].
pub struct State {
    /// The launcher's own window.
    main: AnyWindowHandle,
    pub open: Option<Overlay>,
    /// Opening, between the request and the window being there.
    pending: bool,
    /// The overlay failed to open once: the dialog stays in the launcher's window from then on.
    failed: bool,
}

impl State {
    pub fn new(main: AnyWindowHandle) -> State {
        State {
            main,
            open: None,
            pending: false,
            failed: false,
        }
    }

    /// Whether `window` is the overlay: any window but the launcher's own. Not asked of `open`,
    /// which is set after the overlay's first frame and cleared before its last: in those it
    /// would draw the whole launcher over the launcher, with Home's photo starting its fade
    /// again from the other one (#392).
    pub fn is(&self, window: &Window) -> bool {
        window.window_handle() != self.main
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
    let bounds = window.bounds();
    let focus = if this.updates.is_open() {
        this.updates.focus()
    } else {
        this.prepare_screen.focus()
    };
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
                    if let Some(child) = ns_window(window) {
                        set_alpha(child, 0.);
                    }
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
            this.overlay.open = Some(Overlay { handle, main_ns });
            if this.prepare_screen.open || this.updates.is_open() {
                // Resized while it was opening.
                follow(this, cx);
            } else {
                // Closed while it was opening.
                hide(this, cx);
            }
            cx.notify();
        });
        // The blur's layer only exists once the window has drawn.
        let mut softened = None;
        for _ in 0..BLUR_POLLS {
            cx.background_executor().timer(BLUR_POLL).await;
            let Ok(child) = handle.update(cx, |_, window, _| ns_window(window)) else {
                // Closed meanwhile.
                return;
            };
            softened = child.and_then(soften_blur);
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
        let _ = handle.update(cx, |_, window, cx| {
            if let Some(child) = ns_window(window) {
                if cx.reduce_motion() {
                    set_alpha(child, 1.);
                } else {
                    fade_in(child);
                }
            }
        });
    })
    .detach();
}

/// Gives the overlay, if open, the launcher's place and size: a child window moves with its
/// parent but keeps its own size (#391). Called each time the launcher's window changes.
pub fn follow(this: &Launcher, cx: &mut Context<Launcher>) {
    let Some(overlay) = &this.overlay.open else {
        return;
    };
    let (main, child) = (this.overlay.main, overlay.handle);
    cx.spawn(async move |_, cx| {
        let main = main.update(cx, |_, window, _| ns_window(window));
        let child = child.update(cx, |_, window, _| ns_window(window));
        // Outside of any update: AppKit tells GPUI about the new size before it returns.
        if let (Ok(Some(main)), Ok(Some(child))) = (main, child) {
            match_frame(main, child);
        }
    })
    .detach();
}

/// Closes the overlay, if open, and gives the keyboard back to the launcher's window.
pub fn hide(this: &mut Launcher, cx: &mut Context<Launcher>) {
    let Some(overlay) = this.overlay.open.take() else {
        return;
    };
    let main = this.overlay.main;
    cx.spawn(async move |_, cx| {
        let _ = overlay.handle.update(cx, |_, window, _| {
            if let Some(child) = ns_window(window) {
                detach(overlay.main_ns, child);
            }
            window.remove_window();
        });
        let _ = main.update(cx, |_, window, _| window.activate_window());
    })
    .detach();
    cx.notify();
}

/// The overlay's content: the dialog straight over the blur, and the strip along the top that moves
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

/// What a dialog sits on, over the whole window: a click on it closes the dialog. Over the
/// overlay's blur nothing is added, the blur alone; drawn in the launcher's own window, where
/// nothing blurs, a dim sets the dialog apart.
pub fn backdrop(
    this: &Launcher,
    dialog: gpui::AnyElement,
    close: fn(&mut Launcher, &mut Context<Launcher>),
    cx: &mut Context<Launcher>,
) -> gpui::AnyElement {
    let dim = if this.overlay.shows_dialog() {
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

/// How visible a window is, from 0 to 1, with all it holds: here the dialog and the blur.
fn set_alpha(window: usize, alpha: f64) {
    // SAFETY: a live NSWindow of this app, on the main thread.
    unsafe {
        let _: () = msg_send![window as *mut AnyObject, setAlphaValue: alpha];
    }
}

/// Brings the invisible overlay in: the window over [`FADE_IN`], and its softened blur growing
/// from none over [`BLUR_IN`]. AppKit and Core Animation run both; nothing is redrawn.
fn fade_in(window: usize) {
    // SAFETY: a live NSWindow of this app, on the main thread; the blur's layer is checked, and
    // an animation of a filter it does not have does nothing.
    unsafe {
        let content: *mut AnyObject = msg_send![window as *mut AnyObject, contentView];
        let root: *mut AnyObject = msg_send![content, layer];
        if let Some(backdrop) = find_layer(root, "CABackdropLayer", 0) {
            let number = |value: f64| -> *mut AnyObject {
                msg_send![objc2::class!(NSNumber), numberWithDouble: value]
            };
            let path = NSString::from_str("filters.gaussianBlur.inputRadius");
            let grow: *mut AnyObject =
                msg_send![objc2::class!(CABasicAnimation), animationWithKeyPath: &*path];
            let ease: *mut AnyObject = msg_send![
                objc2::class!(CAMediaTimingFunction),
                functionWithName: &*NSString::from_str("easeOut")
            ];
            let _: () = msg_send![grow, setFromValue: number(0.)];
            let _: () = msg_send![grow, setToValue: number(BLUR_RADIUS)];
            let _: () = msg_send![grow, setDuration: BLUR_IN];
            let _: () = msg_send![grow, setTimingFunction: ease];
            let _: () = msg_send![
                backdrop,
                addAnimation: grow,
                forKey: &*NSString::from_str("blur-in")
            ];
        }
    }
    let context = objc2::class!(NSAnimationContext);
    // SAFETY: as in `set_alpha`; the grouping opened here is closed here.
    unsafe {
        let _: () = msg_send![context, beginGrouping];
        let current: *mut AnyObject = msg_send![context, currentContext];
        let _: () = msg_send![current, setDuration: FADE_IN];
        let animator: *mut AnyObject = msg_send![window as *mut AnyObject, animator];
        let _: () = msg_send![animator, setAlphaValue: 1f64];
        let _: () = msg_send![context, endGrouping];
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

/// Makes the overlay's backdrop a pure blur at [`BLUR_RADIUS`]: the `gaussianBlur` filter of
/// the backdrop layer under its `NSVisualEffectView` gets the radius and stays its only filter
/// (the material's colour filters go), and the layers beside the backdrop, the material's tint
/// and fill, are hidden. Returns what it changed, for the log, or `None` when there is no such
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
        let radius: *mut AnyObject =
            msg_send![objc2::class!(NSNumber), numberWithDouble: BLUR_RADIUS];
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
            "radius {before} -> {BLUR_RADIUS}; scale {scale_before} -> 1; filters dropped: [{}]; layers hidden: [{}]",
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
