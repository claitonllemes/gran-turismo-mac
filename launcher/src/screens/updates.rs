//! The launcher's updates on screen (#386): the notice on Home, What's new with the button that
//! installs, and Support's Updates panel. The work itself is in `crate::updates`.
//!
//! What's new also opens for the running version (#389), from Support and from the version at the
//! foot of the sidebar: then there is nothing to install in it.
//!
//! It is a panel along the launcher's right edge (#395), with the release's picture small at the
//! top. The picture's texts are too small to read there: a click makes it fill the launcher.
//!
//! A check at start that fails only goes to the log; one asked for in Support always answers.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    Animation, AnimationExt, AnyElement, Bounds, Context, FocusHandle, FontWeight, Image,
    ImageFormat, InteractiveElement, KeyDownEvent, MouseButton, ParentElement, Pixels, RenderImage,
    ScrollHandle, StatefulInteractiveElement, Styled, Window, canvas, div, ease_in_out,
    ease_out_quint, img, linear_color_stop, linear_gradient, prelude::FluentBuilder, px, relative,
    rgb,
};
use gpui_component::Disableable;
use gpui_component::button::{Button, ButtonCustomVariant, ButtonVariants};
use gpui_component::text::TextView;
use gpui_component::tooltip::Tooltip;

use prep::i18n::t;
use prep::tr;

use super::settings::{fold, option_row};
use crate::app::{DRAG_H, Launcher};
use crate::art::Icon;
use crate::state::Busy;
use crate::theme::{Palette, Tone};
use crate::ui::{self, any, small};
use crate::updates::{self, File, News, Progress, Update, Version};

/// What's new's width, and what it always leaves of the launcher beside it.
const PANEL_W: f32 = 480.;
const PANEL_LEAVES: f32 = 80.;
const PANEL_PAD: f32 = 28.;
/// How far its shadow reaches beyond it: with the panel out of the launcher, so is the shadow.
const PANEL_SHADOW: f32 = 60.;
/// The panel coming in from the edge, and the picture growing to fill the launcher.
const SLIDE: Duration = Duration::from_millis(320);
const GROW: Duration = Duration::from_millis(320);
/// The picture taking the shimmer's place, and one pass of the shimmer.
const APPEAR: Duration = Duration::from_millis(200);
const PASS: Duration = Duration::from_millis(1400);
/// What stands for the picture while it is on its way; the shimmer over it is white.
const PLACE: u32 = 0xe9e9ed;
/// A picture ready this soon after What's new opened is simply there, with no fade.
const SOON: Duration = Duration::from_millis(150);
/// The longest Home's notice waits for the picture, so What's new opens with it.
const NOTICE_WAIT: Duration = Duration::from_secs(3);
/// The shape the pictures have, until this one arrives.
const PICTURE_ASPECT: f32 = 16. / 9.;
/// The pictures' own page colour (`PAGE` in `examples/release_image.rs`): it fills their rounded
/// corners.
const PICTURE_PAGE: u32 = 0xf5f5f7;

/// The picture of the release What's new shows (#388): read and decoded when What's new opens, from
/// the copy a check already kept (#396).
#[derive(Default)]
enum Picture {
    #[default]
    None,
    Loading,
    Ready(Ready),
}

#[derive(Clone)]
struct Ready {
    image: Arc<RenderImage>,
    /// Width over height.
    aspect: f32,
    /// The shimmer was seen before it, so it fades in.
    late: bool,
}

/// Which release What's new is open for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shown {
    /// The newer one, to install.
    Update,
    /// The running one, to read again.
    Current,
}

#[derive(Default)]
pub struct State {
    /// The newer release, once a check found one.
    update: Option<Update>,
    /// Home may tell of it: its picture is on the Mac, or took too long.
    notice: bool,
    /// What the running version brought, once a check read it.
    current: Option<News>,
    picture: Picture,
    /// The file `picture` is, or is being, read from.
    picture_file: Option<File>,
    checking: bool,
    /// A check ended well, so Support can say there is nothing newer.
    checked: bool,
    /// Why the last check failed; the running version's notes may be waiting for it.
    check_error: Option<String>,
    shown: Option<Shown>,
    /// Set while it is being installed.
    progress: Option<Progress>,
    /// Why the last installation failed, shown in What's new.
    error: Option<String>,
    scroll: ScrollHandle,
    /// The picture fills the launcher.
    enlarged: bool,
    /// Where the small picture was last drawn: the large one grows from there.
    small_at: Rc<Cell<Bounds<Pixels>>>,
    /// Takes the keyboard while What's new is open, for Escape.
    focus: Option<FocusHandle>,
}

impl State {
    pub fn focus(&self) -> Option<FocusHandle> {
        self.focus.clone()
    }

    /// Whether What's new is open.
    pub fn is_open(&self) -> bool {
        self.shown.is_some()
    }

    /// What's new has left the screen.
    pub fn forget(&mut self) {
        self.shown = None;
        self.enlarged = false;
    }

    /// The release What's new is open for, once it is known.
    fn news(&self) -> Option<&News> {
        match self.shown? {
            Shown::Update => self.update.as_ref().map(|update| &update.news),
            Shown::Current => self.current.as_ref(),
        }
    }
}

/// Looks for a newer release. `asked` is a check the player asked for: a failure shows on the
/// screen's banner.
pub fn check(this: &mut Launcher, asked: bool, cx: &mut Context<Launcher>) {
    if this.updates.checking || this.updates.progress.is_some() {
        return;
    }
    this.updates.checking = true;
    this.updates.check_error = None;
    let check = cx
        .background_executor()
        .spawn(async move { updates::check() });
    cx.spawn(async move |this, cx| {
        let result = check.await;
        let _ = this.update(cx, |this, cx| {
            this.updates.checking = false;
            match result {
                Ok(found) => {
                    match &found.update {
                        Some(update) => log::info!("update available: {}", update.news.version),
                        None => log::info!("no update available"),
                    }
                    this.updates.checked = true;
                    this.updates.update = found.update;
                    this.updates.current = found.current;
                    keep_pictures(&this.updates, cx);
                    fetch_picture(this, cx);
                }
                Err(error) => {
                    this.updates.check_error = Some(error.clone());
                    if asked {
                        this.attempt(Err(error), cx);
                    }
                }
            }
            cx.notify();
        });
    })
    .detach();
    cx.notify();
}

/// Opens What's new. The running version's notes may not be here yet (a launcher run from the
/// repository does not check at start, or the check failed): then it opens while they come.
pub fn open(this: &mut Launcher, shown: Shown, window: &mut Window, cx: &mut Context<Launcher>) {
    if shown == Shown::Current && this.updates.current.is_none() {
        check(this, false, cx);
    }
    crate::overlay::settle(this);
    let state = &mut this.updates;
    state.shown = Some(shown);
    state.error = None;
    state.enlarged = false;
    state.scroll = ScrollHandle::new();
    let focus = state.focus.get_or_insert_with(|| cx.focus_handle()).clone();
    window.focus(&focus, cx);
    crate::overlay::show(this, cx);
    fetch_picture(this, cx);
    cx.notify();
}

/// Has the pictures What's new may show on the Mac before it opens, the newer release's first:
/// Home tells of that release once its picture is there (#397).
fn keep_pictures(state: &State, cx: &mut Context<Launcher>) {
    let picture = |news: &News| news.picture.clone();
    let update = state.update.as_ref().and_then(|u| picture(&u.news));
    let current = state.current.as_ref().and_then(picture);
    let files: Vec<File> = update.iter().cloned().chain(current).collect();
    let executor = cx.background_executor().clone();
    let (done, first) = smol::channel::bounded::<()>(1);
    executor
        .spawn(async move {
            if let Some(file) = update {
                updates::picture(&file);
            }
            drop(done);
            updates::keep_pictures(&files);
        })
        .detach();
    cx.spawn(async move |this, cx| {
        let first = async {
            // Ends when the first picture's end drops the sender.
            let _ = first.recv().await;
        };
        smol::future::or(first, executor.timer(NOTICE_WAIT)).await;
        let _ = this.update(cx, |this, cx| {
            this.updates.notice = true;
            cx.notify();
        });
    })
    .detach();
}

/// Fetches the picture of the release What's new is open for, unless it is there already. When it
/// cannot be had, What's new is the notes alone, and opening it again tries again.
fn fetch_picture(this: &mut Launcher, cx: &mut Context<Launcher>) {
    let state = &mut this.updates;
    if !state.is_open() {
        return;
    }
    let file = state.news().and_then(|news| news.picture.clone());
    if state.picture_file != file {
        state.picture = Picture::None;
        state.picture_file = file.clone();
    }
    let (Some(file), Picture::None) = (file, &state.picture) else {
        return;
    };
    state.picture = Picture::Loading;
    let asked = Instant::now();
    let fetch = cx.background_executor().spawn({
        let file = file.clone();
        let svg = cx.svg_renderer();
        // Decoded here too: an `img` that decodes shows nothing meanwhile.
        async move {
            let picture = updates::picture(&file)?;
            let image = Image::from_bytes(ImageFormat::Png, picture.png)
                .to_image_data(svg)
                .inspect_err(|e| log::warn!("release picture: {e:#}"))
                .ok()?;
            Some((image, picture.aspect))
        }
    });
    cx.spawn(async move |this, cx| {
        let picture = fetch.await;
        let _ = this.update(cx, |this, cx| {
            // What's new may have been opened for another release meanwhile.
            if this.updates.picture_file.as_ref() != Some(&file) {
                return;
            }
            this.updates.picture = match picture {
                Some((image, aspect)) => Picture::Ready(Ready {
                    image,
                    aspect,
                    late: asked.elapsed() > SOON,
                }),
                None => Picture::None,
            };
            cx.notify();
        });
    })
    .detach();
}

pub fn close(this: &mut Launcher, cx: &mut Context<Launcher>) {
    crate::overlay::hide(this, cx);
}

/// Escape and the controller's B: from the large picture to the notes, and from them out.
pub fn back(this: &mut Launcher, cx: &mut Context<Launcher>) {
    if this.updates.enlarged {
        enlarge(this, false, cx);
    } else {
        close(this, cx);
    }
}

fn enlarge(this: &mut Launcher, enlarged: bool, cx: &mut Context<Launcher>) {
    this.updates.enlarged = enlarged;
    cx.notify();
}

/// The controller's A in What's new: the main button of the release it shows. Over the large
/// picture, which hides that button, it only goes back to the notes.
pub fn accept(this: &mut Launcher, cx: &mut Context<Launcher>) {
    if this.updates.enlarged {
        return enlarge(this, false, cx);
    }
    match this.updates.shown {
        Some(Shown::Update) => install(this, cx),
        _ => close(this, cx),
    }
}

/// Installs the update and opens the launcher again. A failure shows in What's new, or on the
/// screen's banner when it was closed meanwhile.
pub fn install(this: &mut Launcher, cx: &mut Context<Launcher>) {
    let (Some(update), Some(app)) = (this.updates.update.clone(), updates::installed_app()) else {
        return;
    };
    if let Err(error) = this.backend.begin_update() {
        this.updates.error = Some(error);
        return cx.notify();
    }
    this.updates.error = None;
    this.updates.progress = Some(Progress::Downloading(0.));
    let (sender, receiver) = smol::channel::unbounded();
    let work = cx.background_executor().spawn(async move {
        updates::install(&update, &app, |progress| {
            let _ = sender.try_send(progress);
        })
    });
    cx.spawn(async move |this, cx| {
        // Ends when the work drops its sender.
        while let Ok(progress) = receiver.recv().await {
            let _ = this.update(cx, |this, cx| {
                if this.updates.progress != Some(progress) {
                    this.updates.progress = Some(progress);
                    cx.notify();
                }
            });
        }
        let result = work.await;
        let _ = this.update(cx, |this, cx| {
            if result.is_ok() {
                // Still busy: nothing starts in the moment before the launcher closes.
                return cx.restart();
            }
            this.backend.release();
            this.updates.progress = None;
            if this.updates.is_open() {
                this.updates.error = result.err();
            } else {
                this.attempt(result, cx);
            }
            cx.notify();
        });
    })
    .detach();
    cx.notify();
}

/// What the installation is doing, for Home and What's new.
pub fn step(this: &Launcher) -> String {
    match this.updates.progress {
        Some(Progress::Downloading(done)) => {
            tr!("Baixando · {:.0}%", "Downloading · {:.0}%", done * 100.)
        }
        _ => t("Trocando o app", "Replacing the app").into(),
    }
}

/// Home's notice, alone in the top right corner: a small yellow pill (#394), far from Play
/// and lighter than it. It opens What's new.
pub fn home_notice(this: &Launcher, p: &Palette, cx: &mut Context<Launcher>) -> Option<AnyElement> {
    let update = this.updates.update.as_ref()?;
    if !this.updates.notice {
        return None;
    }
    let label = tr!(
        "Versão {} disponível",
        "Version {} available",
        update.news.version
    );
    let news = &p.news;
    let colours = ButtonCustomVariant::new(cx)
        .color(news.border)
        .foreground(news.text)
        .hover(news.hover)
        .active(news.active);
    Some(any(Button::new("home-update")
        .custom(colours)
        .bg(news.bg)
        .border_1()
        .border_color(news.border)
        .accessibility_label(label.clone())
        .tooltip(t("Ver as novidades", "See What's New"))
        .h(px(34.))
        .px(px(14.))
        .rounded(px(999.))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .child(div().flex_none().size(px(6.)).rounded_full().bg(news.dot))
                .child(div().text_size(px(13.)).child(label)),
        )
        .on_click(cx.listener(|this, _, window, cx| {
            open(this, Shown::Update, window, cx)
        }))))
}

/// Support's panel: the version in use, what the last check found and the button for the next.
pub fn panel(
    this: &Launcher,
    p: &Palette,
    group: fn(&mut Launcher) -> Vec<&mut super::settings::Fold>,
    slot: usize,
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let state = &this.updates;
    let current = Version::current();
    let status = match &state.update {
        Some(update) => tr!(
            "Versão {} disponível",
            "Version {} available",
            update.news.version
        ),
        None if state.checking => t("Procurando", "Checking").into(),
        None if state.checked => t("É a versão mais nova", "This is the newest version").into(),
        None => t("Ainda não verificada", "Not checked yet").into(),
    };
    let button = if state.update.is_some() {
        ui::button("updates-open", t("Ver as novidades", "See What's New"))
            .primary()
            .on_click(cx.listener(|this, _, window, cx| open(this, Shown::Update, window, cx)))
    } else {
        ui::button("updates-check", t("Procurar", "Check Now"))
            .disabled(state.checking)
            .on_click(cx.listener(|this, _, _, cx| check(this, true, cx)))
    };
    let summary = if state.update.is_some() {
        status.clone()
    } else {
        tr!("Versão {current}", "Version {current}")
    };
    let current_news = option_row(
        p,
        "updates-current",
        t("Novidades desta versão", "What's new in this version"),
        tr!("O que a {current} trouxe.", "What {current} brought."),
        t(
            "Vêm do texto da versão no GitHub, então precisam de internet.",
            "They come from the version's text on GitHub, so they need a connection.",
        ),
        any(ui::button("updates-current", t("Abrir", "Open"))
            .on_click(cx.listener(|this, _, window, cx| open(this, Shown::Current, window, cx)))),
    );
    let version = option_row(
        p,
        "updates-version",
        t("Versão do app", "App version"),
        format!("{current} · {status}"),
        t(
            "O launcher procura uma versão nova no GitHub cada vez que abre. Nada é baixado sem \
             você pedir.",
            "The launcher looks for a new version on GitHub each time it opens. Nothing is \
             downloaded unless you ask.",
        ),
        any(button),
    );
    let rows = vec![version, current_news];
    fold(
        p,
        "support-updates",
        Icon::Sparkles,
        t("Atualizações", "Updates"),
        summary,
        &this.support_updates,
        group,
        slot,
        rows,
        cx,
    )
}

/// What's new: the notes of the release and, for a newer one, the one thing to decide under them.
pub fn render(
    this: &mut Launcher,
    p: &Palette,
    window: &mut Window,
    cx: &mut Context<Launcher>,
) -> Option<AnyElement> {
    let state = &this.updates;
    let shown = state.shown?;
    let news = state.news();
    let update = state.update.as_ref().filter(|_| shown == Shown::Update);
    // A release taken back while its notes were open leaves nothing to show.
    if shown == Shown::Update && update.is_none() {
        return None;
    }
    let version = news.map_or(Version::current(), |news| news.version);
    let about = match update {
        Some(update) => tr!(
            "Você usa a {} · {:.0} MB para baixar",
            "You have {} · {:.0} MB to download",
            Version::current(),
            update.package.size as f64 / 1e6
        ),
        None => t("A versão que você usa", "The version you have").into(),
    };

    let viewport = window.viewport_size();
    let width = px(PANEL_W).min(viewport.width - px(PANEL_LEAVES));
    // The picture, or only its place while it arrives.
    let picture = match &state.picture {
        // The release itself is still being read.
        Picture::None if news.is_none() && state.checking => Some((None, PICTURE_ASPECT)),
        Picture::None => None,
        Picture::Loading => Some((None, PICTURE_ASPECT)),
        Picture::Ready(ready) => Some((Some(ready.clone()), ready.aspect)),
    };
    let large = match &state.picture {
        Picture::Ready(ready) if state.enlarged => Some(large_picture(
            ready.image.clone(),
            ready.aspect,
            state.small_at.get(),
            window,
            cx,
        )),
        _ => None,
    };

    let header = div()
        .flex()
        .flex_row()
        .flex_none()
        .items_start()
        .justify_between()
        .px(px(PANEL_PAD))
        .pb(px(20.))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .text_size(px(28.))
                        .font_weight(FontWeight::LIGHT)
                        .line_height(relative(1.1))
                        .child(tr!("Novidades da {}", "What's New in {}", version)),
                )
                .child(small(p, about).text_size(px(13.))),
        )
        .child(
            Button::new("close-updates")
                .ghost()
                .accessibility_label(t("Fechar", "Close"))
                .tooltip(t("Fechar", "Close"))
                .size(px(32.))
                .rounded(px(999.))
                .child(div().text_size(px(18.)).text_color(p.muted).child("×"))
                .mr(px(-8.))
                .on_click(cx.listener(|this, _, _, cx| close(this, cx))),
        );

    let notes = match news {
        Some(news) if !news.notes.is_empty() => news.notes.clone(),
        None if state.checking => t("Buscando no GitHub", "Reading from GitHub").into(),
        None if state.check_error.is_some() => tr!(
            "As novidades não abriram: {}.",
            "The notes could not be read: {}.",
            state.check_error.as_deref().unwrap_or_default()
        ),
        _ => t(
            "Esta versão não traz uma lista de novidades.",
            "This version has no list of what is new.",
        )
        .into(),
    };
    let notes = div()
        .id("update-notes")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .track_scroll(&state.scroll)
        .text_size(px(14.))
        // The room below is inside the scroll, so the text runs down to the divider.
        .child(
            div()
                .px(px(PANEL_PAD))
                .pb(px(20.))
                .children(picture.map(|(ready, aspect)| {
                    small_picture(
                        ready,
                        width - px(2. * PANEL_PAD),
                        aspect,
                        state.small_at.clone(),
                        p,
                        cx,
                    )
                }))
                .child(TextView::markdown("update-notes-text", notes)),
        );

    let installed = updates::installed_app().is_some();
    let footer = match state.progress {
        _ if shown == Shown::Current => div().flex().flex_row().justify_end().child(
            ui::button("news-close", t("Fechar", "Close"))
                .primary()
                .on_click(cx.listener(|this, _, _, cx| close(this, cx))),
        ),
        Some(progress) => {
            let done = match progress {
                Progress::Downloading(done) => done,
                Progress::Installing => 1.,
            };
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(super::home::install_bar(p, done, p.ink))
                .child(small(
                    p,
                    tr!(
                        "{}. O launcher reabre sozinho no fim.",
                        "{}. The launcher opens again by itself at the end.",
                        step(this)
                    ),
                ))
        }
        None => div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(small(
                p,
                if installed {
                    t(
                        "Seus saves e ajustes ficam. O jogo pode pedir para ser reinstalado, \
                         uns 3 minutos.",
                        "Your saves and settings stay. The game may ask to be installed again, \
                         about 3 minutes.",
                    )
                } else {
                    t(
                        "Este launcher roda do repositório e não se atualiza por aqui.",
                        "This launcher runs from the repository and is not updated from here.",
                    )
                },
            ))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(px(10.))
                    .child(
                        ui::button("update-later", t("Depois", "Later"))
                            .on_click(cx.listener(|this, _, _, cx| close(this, cx))),
                    )
                    .child(
                        ui::button("update-now", t("Atualizar", "Update"))
                            .primary()
                            .disabled(!installed || this.backend.busy != Busy::Idle)
                            .on_click(cx.listener(|this, _, _, cx| install(this, cx))),
                    ),
            ),
    };
    let error = state.error.clone().filter(|_| update.is_some());
    let error = error.map(|error| {
        ui::note_box(p, Tone::Error)
            .my(px(0.))
            .mb(px(16.))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(12.))
            .text_size(px(13.))
            .child(div().flex_1().min_w_0().child(tr!(
                "Não foi possível atualizar: {error}.",
                "Could not update: {error}."
            )))
            .child(
                ui::button("update-page", t("Abrir no GitHub", "Open on GitHub")).on_click(
                    |_, _, cx| {
                        cx.open_url(&format!("{}/releases/latest", updates::REPOSITORY));
                    },
                ),
            )
    });

    let panel = div()
        .id("updates-details")
        .absolute()
        .top_0()
        .right_0()
        .h_full()
        .w(width)
        .flex()
        .flex_col()
        .bg(p.panel)
        .shadow_2xl()
        // Below the strip that moves the launcher, which would take the close button's clicks.
        .pt(px(DRAG_H + 4.))
        // A click inside the panel does not reach the backdrop.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(header)
        .child(notes)
        .child(div().flex_none().h(px(1.)).w_full().bg(p.line))
        .child(
            div()
                .flex_none()
                .px(px(PANEL_PAD))
                .py(px(20.))
                .children(error)
                .child(footer),
        );
    let panel = crate::overlay::motion(this, panel, SLIDE, move |panel, at| {
        panel.right(-(width + px(PANEL_SHADOW)) * (1. - at))
    });
    let whole = div()
        .relative()
        .size_full()
        .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
            if event.keystroke.key == "escape" {
                back(this, cx);
            }
        }))
        .when_some(state.focus.as_ref(), |whole, focus| {
            whole.track_focus(focus)
        })
        .child(panel)
        .children(large);
    Some(crate::overlay::backdrop(this, any(whole), close, cx))
}

/// The release's picture over the notes: a click enlarges it.
fn small_picture(
    ready: Option<Ready>,
    width: Pixels,
    aspect: f32,
    at: Rc<Cell<Bounds<Pixels>>>,
    p: &Palette,
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let label = t("Ampliar a imagem", "Enlarge the picture");
    any(div()
        .id("update-picture")
        .relative()
        .w(width)
        .h(width / aspect)
        .mb(px(20.))
        .rounded(px(12.))
        .border_1()
        .border_color(p.line)
        .bg(rgb(PICTURE_PAGE))
        .overflow_hidden()
        .map(|place| match ready {
            None => place.bg(rgb(PLACE)).child(shimmer(width)),
            Some(Ready { image, late, .. }) => place
                .cursor_pointer()
                .hover(|place| place.border_color(p.muted))
                .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
                .on_click(cx.listener(|this, _, _, cx| enlarge(this, true, cx)))
                .child(img(image).size_full().rounded(px(11.)).with_animation(
                    "update-picture-in",
                    Animation::new(APPEAR),
                    move |image, delta| image.opacity(if late { delta } else { 1. }),
                )),
        })
        .child(
            canvas(move |bounds, _, _| at.set(bounds), |_, _, _, _| {})
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
        ))
}

/// The light that keeps passing over the picture's place until it arrives. It has no layout of
/// its own: every release's picture has a different one.
fn shimmer(width: Pixels) -> AnyElement {
    let half = |angle: f32| {
        div().flex_1().h_full().bg(linear_gradient(
            angle,
            linear_color_stop(gpui::white().opacity(0.), 0.),
            linear_color_stop(gpui::white().opacity(0.75), 1.),
        ))
    };
    let band = width * 0.6;
    any(div()
        .absolute()
        .top_0()
        .h_full()
        .w(band)
        .flex()
        .flex_row()
        .child(half(90.))
        .child(half(270.))
        .with_animation(
            "update-picture-shimmer",
            Animation::new(PASS).repeat().with_easing(ease_in_out),
            move |light, delta| light.left((width + band) * delta - band),
        ))
}

/// The picture as large as the launcher, on its own page colour, growing from the small one. It
/// hides the notes, so there is one thing on screen; a click anywhere goes back to them.
fn large_picture(
    image: Arc<RenderImage>,
    aspect: f32,
    from: Bounds<Pixels>,
    window: &Window,
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let room = window.viewport_size();
    let width = room.width.min(room.height * aspect);
    let height = width / aspect;
    let (left, top) = ((room.width - width) / 2., (room.height - height) / 2.);
    let grow = || Animation::new(GROW).with_easing(ease_out_quint());
    any(div()
        .id("update-picture-large")
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .occlude()
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(|this, _, _, cx| enlarge(this, false, cx)))
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .bg(rgb(PICTURE_PAGE))
                .with_animation("update-picture-page", grow(), |page, delta| {
                    page.opacity(delta)
                }),
        )
        .child(img(image).absolute().with_animation(
            "update-picture-grow",
            grow(),
            move |image, delta| {
                let between = |a: Pixels, b: Pixels| a + (b - a) * delta;
                image
                    .left(between(from.origin.x, left))
                    .top(between(from.origin.y, top))
                    .w(between(from.size.width, width))
                    .h(between(from.size.height, height))
            },
        )))
}
