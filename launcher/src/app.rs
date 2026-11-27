//! The window: Home with the car and Play, and the secondary screens (Settings, Controls,
//! Memory card, Preparation), each under a header with its photo and a way back to Home.

use std::path::PathBuf;
use std::time::Instant;

use gpui::{
    AnyElement, App, Context, FontWeight, Global, InteractiveElement, IntoElement, MouseButton,
    ObjectFit,
    ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, StyledImage,
    WeakEntity, Window, div, img, prelude::FluentBuilder, px,
};
use gpui_component::button::{Button, ButtonVariants};

use prep::i18n::t;
use prep::kit::Engine;
use prep::tr;

use crate::art::Photo;
use crate::prepare::Prep;
use crate::screens;
use crate::state::{Backend, GameExit, Status};
use crate::theme::{self, Palette, Tone};
use crate::ui;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    /// The hero: the car, the game's state and Play.
    Home,
    /// The preparation's steps and log, opened from Home or from Settings > Game.
    Prepare,
    Settings,
    Controls,
    Card,
}

impl Screen {
    /// The secondary screens' header: title, one line under it and the photo.
    fn header(self) -> (&'static str, &'static str, Photo) {
        match self {
            Screen::Home => ("", "", Photo::Front),
            Screen::Prepare => (
                t("Preparação", "Preparation"),
                t(
                    "Traduz e compila o jogo no seu Mac.",
                    "Translates and builds the game on your Mac.",
                ),
                Photo::Rear,
            ),
            Screen::Settings => (
                t("Ajustes", "Settings"),
                t(
                    "Imagem, tela, jogo e suporte.",
                    "Picture, display, game and support.",
                ),
                Photo::Side,
            ),
            Screen::Controls => (
                t("Controles", "Controls"),
                t(
                    "Teclado e controles, botão a botão.",
                    "Keyboard and controllers, button by button.",
                ),
                Photo::Rear,
            ),
            Screen::Card => (
                "Memory card",
                t(
                    "Saves, backups e o formato do PCSX2.",
                    "Saves, backups and PCSX2's format.",
                ),
                Photo::Side,
            ),
        }
    }
}

pub struct Launcher {
    pub backend: Backend,
    pub screen: Screen,
    pub status: Status,
    /// The red banner at the top of the screen.
    pub error: Option<SharedString>,
    /// The green banner at the top of the screen, like "Logs exportados".
    pub notice: Option<SharedString>,
    pub last_exit: Option<GameExit>,
    /// Shows the end of the game's log.
    pub show_tail: bool,
    /// The preparation in progress, or the last one.
    pub prep: Prep,
    /// Each screen's own state, in `screens/`.
    pub prepare_screen: screens::prepare::State,
    pub controls: screens::controls::State,
    pub card: screens::card::State,
    /// The open section of Settings.
    pub settings_tab: screens::settings::Tab,
    /// Grows with each status check; only the latest check's result is kept.
    status_generation: u64,
}

/// The widest the screen's content gets: on a large window the panels stay readable instead of
/// stretching across it.
const CONTENT_MAX_W: f32 = 860.;

/// The secondary screens' header, with the photo on its right.
const HEADER_H: f32 = 224.;

/// The strip at the top that stands in for the transparent title bar: dragging it moves the
/// window and a double click zooms it. Nothing clickable sits in it.
pub const DRAG_H: f32 = 40.;

impl Launcher {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Launcher {
        cx.observe_window_appearance(window, |_, window, cx| theme::sync(window, cx))
            .detach();
        // Coming back to the window checks again: the Command Line Tools may have been installed
        // or the ISO moved in the meantime.
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.refresh(cx);
            }
        })
        .detach();
        let backend = Backend::new();
        // The first check runs before the window shows, so Home never draws an empty state.
        let status = crate::state::status(&backend.status_inputs());
        Launcher {
            backend,
            screen: Screen::Home,
            status,
            error: None,
            notice: None,
            last_exit: None,
            show_tail: false,
            prep: Prep::default(),
            prepare_screen: Default::default(),
            controls: Default::default(),
            card: Default::default(),
            settings_tab: Default::default(),
            status_generation: 0,
        }
    }

    /// Checks the tools, the disc and the preparation again, on the background executor: it
    /// reads `CORE.GT4` and runs `xcode-select`. Only what can change the status calls it (the
    /// ISO, a preparation, the game closing, the window coming back), not every click.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.status_generation += 1;
        let generation = self.status_generation;
        let inputs = self.backend.status_inputs();
        let check = cx
            .background_executor()
            .spawn(async move { crate::state::status(&inputs) });
        cx.spawn(async move |this, cx| {
            let status = check.await;
            let _ = this.update(cx, |this, cx| {
                if this.status_generation == generation {
                    this.status = status;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn go(&mut self, screen: Screen, cx: &mut Context<Self>) {
        // Leaving Controls cancels a pending capture, as the old launcher did:
        // otherwise a pad press within 10 s rebinds a button from another tab.
        if self.screen == Screen::Controls && screen != Screen::Controls {
            screens::controls::on_leave(self);
        }
        self.screen = screen;
        self.error = None;
        self.notice = None;
        match screen {
            Screen::Home => {}
            Screen::Prepare => screens::prepare::on_enter(self, cx),
            Screen::Settings => screens::settings::on_enter(self, cx),
            Screen::Controls => screens::controls::on_enter(self, cx),
            Screen::Card => screens::card::on_enter(self, cx),
        }
        cx.notify();
    }

    /// Shows an action's result: an error becomes the red banner, success clears it.
    pub fn attempt(&mut self, result: Result<(), String>, cx: &mut Context<Self>) {
        if let Err(error) = &result {
            log::warn!("error on {:?}: {error}", self.screen);
        }
        self.error = result.err().map(SharedString::from);
        cx.notify();
    }

    /// Opens the logs folder in Finder.
    pub fn open_logs(&mut self, cx: &mut Context<Self>) {
        let result = crate::logs::open_folder(&self.backend.root);
        self.attempt(result, cx);
    }

    /// Asks where to save and writes the `.zip` with the logs; then shows the
    /// file in Finder.
    pub fn export_logs(&mut self, cx: &mut Context<Self>) {
        let dialog = rfd::AsyncFileDialog::new()
            .set_title(t("Exportar logs", "Export Logs"))
            .set_file_name(crate::logs::file_name())
            .add_filter(t("Arquivo zip", "Zip archive"), &["zip"]);
        let root = self.backend.root.clone();
        let summary = self.summary();
        cx.spawn(async move |this, cx| {
            let Some(file) = dialog.save_file().await else {
                return;
            };
            let dest: PathBuf = file.path().to_path_buf();
            let result = {
                let dest = dest.clone();
                cx.background_executor()
                    .spawn(async move { crate::logs::export(&root, &summary, &dest) })
                    .await
            };
            let _ = this.update(cx, |this, cx| {
                if result.is_ok() {
                    let _ = std::process::Command::new("open").arg("-R").arg(&dest).spawn();
                    this.notice = Some(
                        tr!("Logs exportados para {}. Mande esse arquivo junto com o relato do problema.", "Logs exported to {}. Attach this file to your problem report.",
                            dest.display()
                        )
                        .into(),
                    );
                }
                this.attempt(result, cx);
            });
        })
        .detach();
    }

    /// What the launcher knows now, for the log bundle's `system.txt`.
    fn summary(&self) -> String {
        let s = &self.status;
        let disc = match (&s.disc, &s.disc_error) {
            (Some(disc), _) => format!("{} ({})", disc.serial, disc.region),
            (None, Some(error)) => format!("error: {error}"),
            (None, None) => "none".into(),
        };
        let exit = self.last_exit.as_ref().map_or("none".to_string(), |exit| {
            format!(
                "{} after {}, code {:?}",
                exit.reason.as_deref().unwrap_or("no reason"),
                crate::state::duration(exit.seconds),
                exit.code
            )
        });
        let prep = self
            .prep
            .finished
            .map_or("none in this run".to_string(), |f| {
                format!(
                    "{} in {}",
                    if f.ok { "ok" } else { "failed" },
                    crate::state::duration(f.seconds)
                )
            });
        format!(
            "engine: {:?}\n\
             engine build: {}\n\
             game prepared with: {}\n\
             disc: {disc}\n\
             prepared: {}{}\n\
             pending: {} functions, {} VU1 microprograms\n\
             tools: {:?}\n\
             settings: {}\n\
             last preparation: {prep}\n\
             last game session: {exit}\n\
             error on screen: {}",
            self.backend.engine,
            self.backend
                .build
                .as_ref()
                .map_or("unknown".into(), |b| b.to_text()),
            match (&s.game_build, s.prepared) {
                (Some(build), _) => build.to_text(),
                (None, true) => "unknown (stamp without build)".into(),
                (None, false) => "not prepared".into(),
            },
            if s.ready { "yes" } else { "no" },
            s.reason
                .as_ref()
                .map(|r| format!(" ({r})"))
                .unwrap_or_default(),
            s.pending.functions,
            s.pending.programs,
            s.tools,
            self.backend.settings.describe(),
            self.error.as_deref().unwrap_or("none"),
        )
    }

    /// Opens the macOS dialog and changes the ISO.
    pub fn choose_iso(&mut self, cx: &mut Context<Self>) {
        let dialog = rfd::AsyncFileDialog::new()
            .set_title(t(
                "Escolher o ISO do Gran Turismo 4",
                "Choose the Gran Turismo 4 ISO",
            ))
            .add_filter(t("Imagem de disco", "Disc image"), &["iso"]);
        cx.spawn(async move |this, cx| {
            let Some(file) = dialog.pick_file().await else {
                return;
            };
            let path = file.path().to_path_buf();
            let disc = {
                let path = path.clone();
                cx.background_executor()
                    .spawn(async move { crate::state::inspect(&path) })
                    .await
            };
            let _ = this.update(cx, |this, cx| {
                let result = this.backend.choose_iso(path, disc);
                if result.is_ok() {
                    this.last_exit = None;
                    this.refresh(cx);
                }
                this.attempt(result, cx);
            });
        })
        .detach();
    }

    /// Starts the preparation and opens the Prepare screen. Each `prep` event
    /// arrives through the channel and redraws the screen; there is no polling. `quick` skips
    /// the exploration.
    pub fn start_prepare(&mut self, quick: bool, cx: &mut Context<Self>) {
        let receiver = match self.backend.prepare(quick) {
            Ok(receiver) => receiver,
            Err(error) => {
                self.refresh(cx);
                return self.attempt(Err(error), cx);
            }
        };
        self.error = None;
        self.notice = None;
        self.prep = Prep::start();
        self.screen = Screen::Prepare;
        screens::prepare::on_start(self, cx);
        cx.spawn(async move |this, cx| {
            while let Ok(message) = receiver.recv().await {
                let finished = matches!(message, crate::prepare::Message::Finished(_));
                let alive = this.update(cx, |this, cx| {
                    screens::prepare::before_message(this);
                    this.prep.apply(message);
                    if finished {
                        this.backend.release();
                        this.refresh(cx);
                    } else {
                        cx.notify();
                    }
                });
                if alive.is_err() || finished {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    /// Opens `gt4-run` and hides the launcher until the game closes.
    pub fn play(&mut self, cx: &mut Context<Self>) {
        let (child, log) = match self.backend.play() {
            Ok(game) => game,
            Err(error) => {
                // The error may be a stale stamp: Home shows why from the new status.
                self.refresh(cx);
                return self.attempt(Err(error), cx);
            }
        };
        self.error = None;
        self.show_tail = false;
        cx.hide();
        let started = Instant::now();
        let waiting = cx
            .background_executor()
            .spawn(async move { crate::state::wait(child, log, started) });
        cx.spawn(async move |this, cx| {
            let exit = waiting.await;
            let _ = this.update(cx, |this, cx| {
                this.backend.release();
                this.last_exit = Some(exit);
                this.screen = Screen::Home;
                unhide();
                cx.activate(true);
                screens::card::on_game_exit(this, cx);
                this.refresh(cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// `0.1.0 · 161`, with a DEV badge when the engine is the repository (`cargo run`) and not
    /// the app's kit.
    pub fn version(&self, p: &Palette) -> gpui::Div {
        let dev = matches!(self.backend.engine, Engine::Source(_));
        let build = self
            .backend
            .build
            .as_ref()
            .map_or("?".to_string(), |b| b.short());
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.))
            .child(ui::small(
                p,
                format!("{} · {build}", env!("CARGO_PKG_VERSION")),
            ))
            .when(dev, |row| {
                row.child(
                    div()
                        .px(px(5.))
                        .rounded(px(4.))
                        .bg(p.accent)
                        .text_color(gpui::white())
                        .text_size(px(10.))
                        .font_weight(FontWeight::BOLD)
                        .child("DEV"),
                )
            })
    }

    fn body(
        &mut self,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        match self.screen {
            Screen::Home => Vec::new(),
            Screen::Prepare => screens::prepare::render(self, p, window, cx),
            Screen::Settings => screens::settings::render(self, p, window, cx),
            Screen::Controls => screens::controls::render(self, p, window, cx),
            Screen::Card => screens::card::render(self, p, window, cx),
        }
    }

    /// The secondary screens' header: back to Home, the title and the photo on the right,
    /// which fades into the same grey as the window.
    fn header(&self, p: &Palette, cx: &mut Context<Self>) -> gpui::Div {
        let (title, subtitle, photo) = self.screen.header();
        // The photo is drawn taller than the header and cropped, so the car fills it: the
        // studio floor above and below the car is empty.
        let photo_h = HEADER_H * 1.5;
        let photo_w = photo_h * 1400. / 751.;
        let back_text = (p.muted, p.text);
        div()
            .relative()
            .flex_none()
            .h(px(HEADER_H))
            .w_full()
            .overflow_hidden()
            .bg(p.bg)
            .child(
                img(crate::art::image(photo))
                    .absolute()
                    .top(px(-(photo_h - HEADER_H) * 0.55))
                    .right(px(-photo_w * 0.08))
                    .w(px(photo_w))
                    .h(px(photo_h))
                    .object_fit(ObjectFit::Contain),
            )
            .child(
                // The text lines up with the panels below: same centred column.
                content_column()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h_full()
                    .justify_between()
                    .pt(px(DRAG_H + 6.))
                    .pb(px(26.))
                    .child(
                        div()
                            .id("back")
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.))
                            .cursor_pointer()
                            .text_size(px(13.))
                            .text_color(back_text.0)
                            .hover(move |style| style.text_color(back_text.1))
                            .on_click(cx.listener(|this, _, _, cx| this.go(Screen::Home, cx)))
                            .child("‹")
                            .child(ui::wordmark(p, 13.).text_color(back_text.0)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_size(px(34.))
                                    .font_weight(FontWeight::LIGHT)
                                    .child(title),
                            )
                            .child(ui::muted(p, subtitle).text_size(px(13.))),
                    ),
            )
    }
}

impl Render for Launcher {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::current(cx);
        let error = self.error.clone().map(|error| {
            banner(&p, Tone::Error, "dismiss-error", error, cx, |this| {
                this.error = None
            })
        });
        let notice = self.notice.clone().map(|notice| {
            banner(&p, Tone::Ok, "dismiss-notice", notice, cx, |this| {
                this.notice = None
            })
        });
        let banners: Vec<gpui::Div> = error.into_iter().chain(notice).collect();
        let root = div()
            .size_full()
            .bg(p.bg)
            .text_color(p.text)
            .text_size(px(14.));
        let drag = div()
            .id("drag")
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(DRAG_H))
            .on_mouse_down(MouseButton::Left, |event, window, _| {
                if event.click_count == 2 {
                    window.titlebar_double_click();
                } else {
                    window.start_window_move();
                }
            });
        if self.screen == Screen::Home {
            return root
                .relative()
                .child(screens::home::render(self, &p, banners, cx))
                .child(drag);
        }
        let any_banner = !banners.is_empty();
        let tabs = (self.screen == Screen::Settings)
            .then(|| screens::settings::tabs(self, &p, cx));
        let body = self.body(&p, window, cx);
        // The banners stay above the scrolling content, so an error shows even when the screen
        // is scrolled down (the end of the Controls table, the Prepare log).
        let column = content_column;
        root.relative()
            .flex()
            .flex_col()
            .child(self.header(&p, cx))
            .children(tabs)
            .when(any_banner, |screen| {
                screen.child(
                    div().flex().flex_col().flex_none().child(
                        column()
                            .pt(px(14.))
                            .gap(px(8.))
                            .children(banners),
                    ),
                )
            })
            .child(
                div()
                    .id("screen")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(
                        column()
                            .pt(px(if any_banner { 14. } else { 20. }))
                            .pb(px(32.))
                            .gap(px(14.))
                            .children(body),
                    ),
            )
            .child(drag)
    }
}

/// The secondary screens' centred column, shared by the header text, the Settings sections
/// and the panels, so they all start at the same left edge.
pub fn content_column() -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .w_full()
        .max_w(px(CONTENT_MAX_W))
        .mx_auto()
        .px(px(28.))
}

/// A banner with a × that closes it.
fn banner(
    p: &Palette,
    tone: Tone,
    id: &'static str,
    text: SharedString,
    cx: &mut Context<Launcher>,
    close: fn(&mut Launcher),
) -> gpui::Div {
    ui::note_box(p, tone)
        .my(px(0.))
        .flex()
        .flex_row()
        .items_start()
        .gap(px(10.))
        .child(div().flex_1().min_w_0().pt(px(2.)).child(text))
        .child(
            Button::new(id)
                .ghost()
                .compact()
                .accessibility_label(t("Fechar", "Dismiss"))
                .tooltip(t("Fechar", "Dismiss"))
                .rounded(px(6.))
                .child(div().text_size(px(15.)).child("×"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    close(this);
                    cx.notify();
                })),
        )
}

/// The launcher, for the app menu actions, which have no window.
pub struct Handle(pub WeakEntity<Launcher>);

impl Global for Handle {}

/// Runs `f` on the launcher, if the window still exists.
pub fn with_launcher(cx: &mut App, f: impl FnOnce(&mut Launcher, &mut Context<Launcher>)) {
    if let Some(handle) = cx.try_global::<Handle>() {
        let launcher = handle.0.clone();
        let _ = launcher.update(cx, f);
    }
}

/// The "Export logs…" button of the error banners and of Settings.
pub fn export_logs_button(id: &'static str, cx: &mut Context<Launcher>) -> Button {
    ui::button(id, t("Exportar logs…", "Export Logs…"))
        .on_click(cx.listener(|this, _, _, cx| this.export_logs(cx)))
}

/// Shows the launcher's windows again after `cx.hide()`, even when macOS
/// refuses the activation request that follows (cooperative activation, 14+).
fn unhide() {
    if let Some(mtm) = objc2::MainThreadMarker::new() {
        objc2_app_kit::NSApplication::sharedApplication(mtm).unhideWithoutActivation();
    }
}
