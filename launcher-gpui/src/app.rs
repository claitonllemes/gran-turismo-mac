//! A janela: barra lateral com as abas e a tela da aba aberta.

use std::time::Instant;

use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Render,
    SharedString, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
};

use crate::prepare::{Prep, StepState};
use crate::state::{Backend, Busy, GameExit, Status};
use crate::theme::{self, Palette, Tone};
use crate::ui;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Home,
    Prepare,
    Settings,
    Controls,
    Card,
}

const SCREENS: [(Screen, &str); 5] = [
    (Screen::Home, "Início"),
    (Screen::Prepare, "Preparar"),
    (Screen::Settings, "Ajustes"),
    (Screen::Controls, "Controles"),
    (Screen::Card, "Memory card"),
];

pub struct Launcher {
    pub backend: Backend,
    pub screen: Screen,
    pub status: Status,
    /// A faixa vermelha no topo da tela.
    pub error: Option<SharedString>,
    pub last_exit: Option<GameExit>,
    /// Mostra o fim do log do jogo.
    pub show_tail: bool,
    /// A preparação em andamento ou a última.
    pub prep: Prep,
}

impl Launcher {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Launcher {
        cx.observe_window_appearance(window, |_, window, cx| theme::sync(window, cx))
            .detach();
        let backend = Backend::new();
        let status = backend.status();
        Launcher {
            backend,
            screen: Screen::Home,
            status,
            error: None,
            last_exit: None,
            show_tail: false,
            prep: Prep::default(),
        }
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.status = self.backend.status();
        cx.notify();
    }

    pub fn go(&mut self, screen: Screen, cx: &mut Context<Self>) {
        self.screen = screen;
        cx.notify();
    }

    /// Roda uma ação; um erro vira a faixa vermelha.
    pub fn attempt(&mut self, result: Result<(), String>, cx: &mut Context<Self>) {
        self.error = result.err().map(SharedString::from);
        self.refresh(cx);
    }

    /// Abre o diálogo do macOS e troca o ISO.
    pub fn choose_iso(&mut self, cx: &mut Context<Self>) {
        let dialog = rfd::AsyncFileDialog::new()
            .set_title("Escolher o ISO do Gran Turismo 4")
            .add_filter("Imagem de disco", &["iso"]);
        cx.spawn(async move |this, cx| {
            let Some(file) = dialog.pick_file().await else {
                return;
            };
            let path = file.path().to_path_buf();
            let _ = this.update(cx, |this, cx| {
                let result = this.backend.choose_iso(path);
                if result.is_ok() {
                    this.last_exit = None;
                }
                this.attempt(result, cx);
            });
        })
        .detach();
    }

    /// Começa a preparação e abre a tela Preparar. Cada evento do `prep`
    /// chega pelo canal e redesenha a tela; não há polling.
    pub fn start_prepare(&mut self, cx: &mut Context<Self>) {
        let receiver = match self.backend.prepare() {
            Ok(receiver) => receiver,
            Err(error) => return self.attempt(Err(error), cx),
        };
        self.error = None;
        self.prep = Prep::start();
        self.screen = Screen::Prepare;
        cx.spawn(async move |this, cx| {
            while let Ok(message) = receiver.recv().await {
                let finished = matches!(message, crate::prepare::Message::Finished(_));
                let alive = this.update(cx, |this, cx| {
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
        self.refresh(cx);
    }

    /// Abre o `gt4-run` e esconde o launcher até o jogo fechar.
    pub fn play(&mut self, cx: &mut Context<Self>) {
        let (child, log) = match self.backend.play() {
            Ok(game) => game,
            Err(error) => return self.attempt(Err(error), cx),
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
                cx.activate(true);
                this.refresh(cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn nav(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let tabs = SCREENS.iter().map(|&(screen, label)| {
            let active = self.screen == screen;
            let preparing = screen == Screen::Prepare && self.backend.busy == Busy::Preparing;
            div()
                .id(label)
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(10.))
                .py(px(8.))
                .rounded(px(7.))
                .cursor_pointer()
                .text_color(if active { p.text } else { p.muted })
                .when(active, |tab| tab.bg(p.panel_2))
                .when(!active, |tab| {
                    let (hover_bg, hover_text) = (p.panel, p.text);
                    tab.hover(move |style| style.bg(hover_bg).text_color(hover_text))
                })
                .on_click(cx.listener(move |this, _, _, cx| this.go(screen, cx)))
                .child(label)
                .when(preparing, |tab| {
                    tab.child(div().size(px(7.)).rounded_full().bg(p.accent))
                })
        });
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(190.))
            .h_full()
            .px(px(10.))
            .py(px(18.))
            .gap(px(2.))
            .bg(p.nav)
            .border_r_1()
            .border_color(p.line)
            .child(
                div()
                    .px(px(10.))
                    .pb(px(16.))
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight::BOLD)
                            .child("Gran Turismo 4"),
                    )
                    .child(ui::small(p, "para macOS")),
            )
            .children(tabs)
    }

    /// Até a #38: só a etapa atual e a última linha do log.
    fn prepare_placeholder(&self, p: &Palette) -> Vec<AnyElement> {
        let running = crate::prepare::STEPS
            .iter()
            .position(|&(step, _)| self.prep.step(step).state == StepState::Running);
        let line = match (self.backend.busy, running, self.prep.finished) {
            (Busy::Preparing, Some(index), _) => {
                let (step, label) = crate::prepare::STEPS[index];
                let detail = &self.prep.step(step).detail;
                format!("Preparando: {}/7 {label}. {detail}", index + 1)
            }
            (Busy::Preparing, None, _) => "Preparando…".to_string(),
            (_, _, Some(done)) if done.ok => format!(
                "Pronto em {}. Volte ao Início para jogar.",
                crate::state::duration(done.seconds)
            ),
            (_, _, Some(_)) => "A preparação falhou.".to_string(),
            _ => "Use o botão Preparar do Início.".to_string(),
        };
        let mut items = vec![
            ui::any(ui::muted(
                p,
                "A tela completa ainda não foi portada para o GPUI (#38).",
            )),
            ui::any(div().mt(px(8.)).child(line)),
        ];
        if let Some(last) = self.prep.log.back() {
            items.push(ui::any(
                ui::small(p, last.text.clone())
                    .mt(px(6.))
                    .font_family(ui::MONO),
            ));
        }
        vec![ui::any(ui::card(p, "Preparar", items))]
    }

    fn body(&mut self, p: &Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        match self.screen {
            Screen::Home => crate::home::render(self, p, cx),
            Screen::Prepare => self.prepare_placeholder(p),
            other => {
                let (name, issue) = match other {
                    Screen::Settings => ("Ajustes", 39),
                    Screen::Controls => ("Controles", 40),
                    _ => ("Memory card", 41),
                };
                vec![ui::any(ui::card(
                    p,
                    name,
                    vec![ui::any(ui::muted(
                        p,
                        format!("Esta tela ainda não foi portada para o GPUI (#{issue})."),
                    ))],
                ))]
            }
        }
    }
}

impl Render for Launcher {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::current(cx);
        let error = self
            .error
            .clone()
            .map(|error| ui::note(&p, Tone::Error, error));
        let body = self.body(&p, cx);
        div()
            .flex()
            .flex_row()
            .size_full()
            .bg(p.bg)
            .text_color(p.text)
            .text_size(px(14.))
            .child(self.nav(&p, cx))
            .child(
                div()
                    .id("screen")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .h_full()
                    .overflow_y_scroll()
                    .px(px(26.))
                    .pt(px(22.))
                    .pb(px(30.))
                    .gap(px(14.))
                    .children(error)
                    .children(body),
            )
    }
}
