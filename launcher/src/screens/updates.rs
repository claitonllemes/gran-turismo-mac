//! The launcher's updates on screen (#386): the notice on Home, What's new with the button that
//! installs, and Support's Updates panel. The work itself is in `crate::updates`.
//!
//! A check at start that fails only goes to the log; one asked for in Support always answers.

use std::sync::Arc;

use gpui::{
    AnyElement, Context, FocusHandle, FontWeight, Image, ImageFormat, InteractiveElement,
    KeyDownEvent, MouseButton, ParentElement, ScrollHandle, StatefulInteractiveElement, Styled,
    Window, div, img, prelude::FluentBuilder, px, relative, rgb,
};
use gpui_component::Disableable;
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::text::TextView;

use prep::i18n::t;
use prep::tr;

use super::settings::{fold, new_dot, option_row};
use crate::app::Launcher;
use crate::art::Icon;
use crate::state::Busy;
use crate::theme::{Palette, Tone};
use crate::ui::{self, any, small};
use crate::updates::{self, Progress, Update, Version};

/// The widest and tallest What's new gets; on a smaller window it keeps a margin around it.
const MODAL_W: f32 = 640.;
const MODAL_H: f32 = 640.;
const MODAL_MARGIN: f32 = 40.;
/// With the release's picture the window is wider, so the small texts drawn in it can be read, and
/// closer to the edges. It is as wide as leaves the whole picture on screen over the start of the
/// notes (`PEEK`), which says there is more below.
const PICTURE_W: f32 = 1000.;
const PICTURE_MARGIN: f32 = 28.;
const PEEK: f32 = 44.;
/// What the header over the picture and the footer take of the height.
const PICTURE_CHROME: f32 = 72. + 75.;
/// The shape the pictures have, until this one arrives.
const PICTURE_ASPECT: f32 = 16. / 9.;
/// The pictures' own page colour (`PAGE` in `examples/release_image.rs`): it fills their rounded
/// corners.
const PICTURE_PAGE: u32 = 0xf5f5f7;

/// The newest release's picture (#388): fetched when What's new opens, never before.
#[derive(Default)]
enum Picture {
    #[default]
    None,
    Loading,
    /// With its width over height.
    Ready(Arc<Image>, f32),
}

#[derive(Default)]
pub struct State {
    /// The newer release, once a check found one.
    update: Option<Update>,
    picture: Picture,
    checking: bool,
    /// A check ended well, so Support can say there is nothing newer.
    checked: bool,
    /// Whether What's new is open.
    pub open: bool,
    /// Set while it is being installed.
    progress: Option<Progress>,
    /// Why the last installation failed, shown in What's new.
    error: Option<String>,
    scroll: ScrollHandle,
    /// Takes the keyboard while What's new is open, for Escape.
    focus: Option<FocusHandle>,
}

impl State {
    pub fn focus(&self) -> Option<FocusHandle> {
        self.focus.clone()
    }
}

/// Looks for a newer release. `asked` is a check the player asked for: a failure shows on the
/// screen's banner.
pub fn check(this: &mut Launcher, asked: bool, cx: &mut Context<Launcher>) {
    if this.updates.checking || this.updates.progress.is_some() {
        return;
    }
    this.updates.checking = true;
    let check = cx
        .background_executor()
        .spawn(async move { updates::check() });
    cx.spawn(async move |this, cx| {
        let result = check.await;
        let _ = this.update(cx, |this, cx| {
            this.updates.checking = false;
            match result {
                Ok(update) => {
                    match &update {
                        Some(update) => log::info!("update available: {}", update.version),
                        None => log::info!("no update available"),
                    }
                    this.updates.checked = true;
                    if this.updates.update != update {
                        this.updates.picture = Picture::None;
                        this.updates.update = update;
                    }
                }
                Err(error) if asked => this.attempt(Err(error), cx),
                Err(_) => {}
            }
            cx.notify();
        });
    })
    .detach();
    cx.notify();
}

pub fn open(this: &mut Launcher, window: &mut Window, cx: &mut Context<Launcher>) {
    let state = &mut this.updates;
    state.open = true;
    state.error = None;
    state.scroll = ScrollHandle::new();
    let focus = state.focus.get_or_insert_with(|| cx.focus_handle()).clone();
    window.focus(&focus, cx);
    crate::overlay::show(this, window, cx);
    fetch_picture(this, cx);
    cx.notify();
}

/// Fetches the picture, once per release. When it cannot be had, What's new is the notes alone,
/// and opening it again tries again.
fn fetch_picture(this: &mut Launcher, cx: &mut Context<Launcher>) {
    let state = &mut this.updates;
    let file = state.update.as_ref().and_then(|u| u.picture.clone());
    let (Some(file), Picture::None) = (file, &state.picture) else {
        return;
    };
    state.picture = Picture::Loading;
    let fetch = cx.background_executor().spawn({
        let file = file.clone();
        async move { updates::picture(&file) }
    });
    cx.spawn(async move |this, cx| {
        let picture = fetch.await;
        let _ = this.update(cx, |this, cx| {
            // A newer release may have been found meanwhile, with a picture of its own.
            let current = this.updates.update.as_ref();
            if current.and_then(|u| u.picture.as_ref()) != Some(&file) {
                return;
            }
            this.updates.picture = match picture {
                Some(picture) => Picture::Ready(
                    Arc::new(Image::from_bytes(ImageFormat::Png, picture.png)),
                    picture.aspect,
                ),
                None => Picture::None,
            };
            cx.notify();
        });
    })
    .detach();
}

pub fn close(this: &mut Launcher, cx: &mut Context<Launcher>) {
    this.updates.open = false;
    crate::overlay::hide(this, cx);
    cx.notify();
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
            if this.updates.open {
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

/// Home's notice, alone in the top right corner: a small white pill with the dot that marks
/// something new, far from Play and lighter than it. It opens What's new.
pub fn home_notice(this: &Launcher, p: &Palette, cx: &mut Context<Launcher>) -> Option<AnyElement> {
    let update = this.updates.update.as_ref()?;
    let label = tr!(
        "Versão {} disponível",
        "Version {} available",
        update.version
    );
    Some(any(Button::new("home-update")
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
                .child(new_dot(p))
                .child(div().text_size(px(13.)).child(label)),
        )
        .on_click(
            cx.listener(|this, _, window, cx| open(this, window, cx)),
        )))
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
            update.version
        ),
        None if state.checking => t("Procurando", "Checking").into(),
        None if state.checked => t("É a versão mais nova", "This is the newest version").into(),
        None => t("Ainda não verificada", "Not checked yet").into(),
    };
    let button = if state.update.is_some() {
        ui::button("updates-open", t("Ver as novidades", "See What's New"))
            .primary()
            .on_click(cx.listener(|this, _, window, cx| open(this, window, cx)))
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
    let rows = vec![option_row(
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
    )];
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

/// What's new: the notes of the release, and under them the one thing to decide.
pub fn render(
    this: &mut Launcher,
    p: &Palette,
    window: &mut Window,
    cx: &mut Context<Launcher>,
) -> Option<AnyElement> {
    let state = &this.updates;
    let update = state.update.as_ref().filter(|_| state.open)?;

    let viewport = window.viewport_size();
    // The picture with its width and height, or only its place while it arrives.
    let picture = match &state.picture {
        Picture::None => None,
        Picture::Loading => Some((None, PICTURE_ASPECT)),
        Picture::Ready(image, aspect) => Some((Some(image.clone()), *aspect)),
    }
    .map(|(image, aspect)| {
        let room = viewport.height - px(2. * PICTURE_MARGIN + PICTURE_CHROME + PEEK);
        let width = (viewport.width - px(2. * PICTURE_MARGIN))
            .min(px(PICTURE_W))
            .min(room * aspect)
            .max(px(MODAL_W));
        (image, width, width / aspect)
    });
    let wide = picture.is_some();

    let header = div()
        .flex()
        .flex_row()
        .flex_none()
        .items_start()
        .justify_between()
        .px(px(36.))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                // Over the picture the header is one line, to leave it the height.
                .when(wide, |title| {
                    title.flex_row().items_baseline().gap(px(14.)).pb(px(16.))
                })
                .child(
                    div()
                        .text_size(px(28.))
                        .font_weight(FontWeight::LIGHT)
                        .line_height(relative(1.1))
                        .child(tr!("Novidades da {}", "What's New in {}", update.version)),
                )
                .child(
                    small(
                        p,
                        tr!(
                            "Você usa a {} · {:.0} MB para baixar",
                            "You have {} · {:.0} MB to download",
                            Version::current(),
                            update.package.size as f64 / 1e6
                        ),
                    )
                    .text_size(px(13.)),
                ),
        )
        .child(
            Button::new("close-updates")
                .ghost()
                .accessibility_label(t("Fechar", "Close"))
                .tooltip(t("Fechar", "Close"))
                .size(px(32.))
                .rounded(px(999.))
                .mr(px(-8.))
                .mt(px(-4.))
                .child(div().text_size(px(18.)).text_color(p.muted).child("×"))
                .on_click(cx.listener(|this, _, _, cx| close(this, cx))),
        );

    let notes = if update.notes.is_empty() {
        t(
            "Esta versão não traz uma lista de novidades.",
            "This version has no list of what is new.",
        )
        .to_string()
    } else {
        update.notes.clone()
    };
    let notes = div()
        .id("update-notes")
        .flex_1()
        .min_h_0()
        .when(!wide, |notes| notes.mt(px(20.)))
        .overflow_y_scroll()
        .track_scroll(&state.scroll)
        .text_size(px(14.))
        // Edge to edge, over the notes.
        .children(picture.as_ref().map(|(image, width, height)| {
            div()
                .w(*width)
                .h(*height)
                .bg(rgb(PICTURE_PAGE))
                .children(image.clone().map(|image| img(image).size_full()))
        }))
        // The room below is inside the scroll, so the text runs down to the divider.
        .child(
            div()
                .px(px(36.))
                .when(wide, |notes| notes.pt(px(20.)))
                .pb(px(20.))
                .child(TextView::markdown("update-notes-text", notes)),
        );

    let installed = updates::installed_app().is_some();
    let footer = match state.progress {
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
            .flex_row()
            .items_center()
            .gap(px(10.))
            .child(
                small(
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
                )
                .flex_1()
                .min_w_0()
                .pr(px(14.)),
            )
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
    };
    let error = state.error.clone().map(|error| {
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

    let (width, height) = match &picture {
        // On a tall screen more of the notes shows, up to a point.
        Some((_, width, height)) => (
            *width,
            (viewport.height - px(2. * PICTURE_MARGIN))
                .min(*height + px(PICTURE_CHROME + 5. * PEEK)),
        ),
        None => (
            (viewport.width - px(2. * MODAL_MARGIN)).min(px(MODAL_W)),
            (viewport.height - px(2. * MODAL_MARGIN)).min(px(MODAL_H)),
        ),
    };
    let modal = div()
        .id("updates-details")
        .flex()
        .flex_col()
        .w(width)
        .max_h(height)
        .bg(p.panel)
        .rounded(px(20.))
        .shadow_2xl()
        .pt(px(if wide { 22. } else { 30. }))
        // A click inside the modal does not reach the backdrop.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
            if event.keystroke.key == "escape" {
                close(this, cx);
            }
        }))
        .when_some(state.focus.as_ref(), |modal, focus| {
            modal.track_focus(focus)
        })
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(header)
                .child(notes),
        )
        .child(div().flex_none().h(px(1.)).w_full().bg(p.line))
        .child(
            div()
                .flex_none()
                .px(px(36.))
                .py(px(20.))
                .children(error)
                .child(footer),
        );
    Some(crate::overlay::backdrop(this, any(modal), close, cx))
}
