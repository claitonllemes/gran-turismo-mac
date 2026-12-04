//! The Game section of Settings, laid out by importance like Video and Memory card (#202): one
//! panel with the game's state and the one action that matters on top and, under a divider, the
//! space the launcher's files take in a segmented bar; then the gameplay options kept in the
//! game's `options.txt` (#231) and the ISO and Uninstall, each in a folded panel. The versions
//! are in the sidebar's About popover.

use gpui::{
    AnyElement, Context, FontWeight, Hsla, InteractiveElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px, relative, rgb,
};
use gpui_component::button::ButtonVariants;
use gpui_component::switch::Switch;
use gpui_component::tooltip::Tooltip;
use gpui_component::{Disableable, FocusableExt};

use prep::i18n::t;
use prep::tr;

use super::settings::{fold, option_row};
use crate::app::{Launcher, Removal};
use crate::art::Icon;
use crate::data::{Part, Usage, bytes};
use crate::state::Busy;
use crate::theme::{Palette, Tone};
use crate::ui::{self, any, muted, note, small};

/// Called when the section opens: reads the gameplay options from `options.txt`, which the game's
/// own menu may have changed, and measures the storage.
pub fn on_enter(this: &mut Launcher, cx: &mut Context<Launcher>) {
    this.arcade_courses = crate::options::arcade_courses(&this.backend.root);
    measure(this, cx);
}

/// Measures the space the launcher's files take, on the background executor, and redraws.
/// Called when the section opens and after each status check while it is on screen.
pub fn measure(this: &mut Launcher, cx: &mut Context<Launcher>) {
    let root = this.backend.root.clone();
    let task = cx
        .background_executor()
        .spawn(async move { crate::data::usage(&root) });
    cx.spawn(async move |this, cx| {
        let usage = task.await;
        let _ = this.update(cx, |this, cx| {
            this.game_usage = Some(usage);
            cx.notify();
        });
    })
    .detach();
}

pub fn render(this: &Launcher, p: &Palette, cx: &mut Context<Launcher>) -> Vec<AnyElement> {
    // The divider runs edge to edge of the panel, so the padding is on the two halves instead.
    let panel = div()
        .flex()
        .flex_col()
        .bg(p.panel)
        .rounded(px(14.))
        .overflow_hidden()
        .child(
            div()
                .px(px(30.))
                .pt(px(28.))
                .pb(px(24.))
                .child(status(this, p, cx)),
        )
        .child(div().h(px(1.)).w_full().bg(p.line))
        .child(
            div()
                .px(px(30.))
                .pt(px(22.))
                .pb(px(28.))
                .child(storage(this.game_usage.as_ref(), p)),
        );
    vec![any(panel), gameplay(this, p, cx), advanced(this, p, cx)]
}

/// Options the game has no setting for, kept in `options.txt` with the in-game menu's own (epic
/// #132): Every course in Arcade (#231). The game writes that file while it runs, so the switch
/// waits for it to close; its menu has the same row.
fn gameplay(this: &Launcher, p: &Palette, cx: &mut Context<Launcher>) -> AnyElement {
    let on = this.arcade_courses;
    let playing = this.backend.busy == Busy::Playing;
    let label = t("Todos os circuitos no Arcade", "Every course in Arcade");
    let switch = Switch::new("arcade-courses")
        .checked(on)
        .color(p.ink)
        .disabled(playing)
        .focus_ring(false)
        .accessibility_label(label)
        .on_click(cx.listener(|this, on: &bool, _, cx| {
            let on = *on;
            let result = crate::options::set_arcade_courses(&this.backend.root, on)
                .map_err(|e| e.to_string());
            if result.is_ok() {
                this.arcade_courses = on;
            }
            this.attempt(result, cx);
        }));
    let row = option_row(
        p,
        "arcade-courses",
        label,
        if playing {
            t(
                "O jogo está aberto: mude no menu do jogo (Esc), em Corrida.",
                "The game is open: change it in the game's menu (Esc), under Driving.",
            )
        } else {
            t(
                "O Arcade oferece todos os circuitos, mesmo os que o save não liberou.",
                "Arcade offers every course, even those the save has not unlocked.",
            )
        },
        t(
            "O save não muda: desligado, o Arcade volta a mostrar só os circuitos liberados. O \
             GT Mode e as licenças não mudam. O menu do jogo (Esc) tem a mesma opção, em Corrida.",
            "The save does not change: off, Arcade shows only the unlocked courses again. GT \
             Mode and the licences do not change. The game's menu (Esc) has the same option, \
             under Driving.",
        ),
        any(switch),
    );
    let summary = if on {
        t("Todos os circuitos no Arcade", "Every course in Arcade")
    } else {
        t("Como no PS2", "As on a PS2")
    };
    fold(
        p,
        "game-gameplay",
        Icon::Game,
        t("Jogabilidade", "Gameplay"),
        summary.to_string(),
        &this.game_gameplay,
        |this| vec![&mut this.game_gameplay, &mut this.game_advanced],
        0,
        vec![row],
        cx,
    )
}

/// The game's state: the disc's serial and region, the state in a headline with one line under
/// it, and on the right the action the state calls for: Choose ISO, Install, Reinstall or Quick
/// Install. A plain Reinstall is a secondary button: an installed game does not need it.
fn status(this: &Launcher, p: &Palette, cx: &mut Context<Launcher>) -> AnyElement {
    let s = &this.status;
    let busy = this.backend.busy;
    let idle = busy == Busy::Idle;
    let quick = s.ready && idle && s.pending.any();
    // The details only say something about an install this session ran.
    let ran = this.prep.started.is_some();

    let label: String = match &s.disc {
        Some(disc) => format!("{} · {}", disc.serial, disc.region).to_uppercase(),
        None => t("SEM DISCO", "NO DISC").into(),
    };
    let (headline, detail): (String, Option<String>) = match busy {
        Busy::Preparing => (
            t("Instalando", "Installing").into(),
            Some(
                t(
                    "Acompanhe na janela da instalação.",
                    "Follow it in the installation window.",
                )
                .into(),
            ),
        ),
        Busy::Fonts => (
            t("Preparando o texto nítido", "Preparing sharp text").into(),
            Some(t("O jogo abre em seguida.", "The game opens next.").into()),
        ),
        Busy::Playing => (
            t("O jogo está aberto", "The game is open").into(),
            Some(
                t(
                    "Feche-o para reinstalar ou desinstalar.",
                    "Close it to reinstall or uninstall.",
                )
                .into(),
            ),
        ),
        Busy::Idle if s.disc.is_none() => (
            t("Não instalado", "Not installed").into(),
            Some(
                t(
                    "Escolha a imagem ISO do seu disco de Gran Turismo 4.",
                    "Choose the ISO image of your Gran Turismo 4 disc.",
                )
                .into(),
            ),
        ),
        Busy::Idle if s.ready => (
            t("Instalado", "Installed").into(),
            Some(match &s.game_build {
                Some(build) => tr!("Instalado com o {}", "Installed with {}", build.label()),
                None => t("Pronto para jogar.", "Ready to play.").into(),
            }),
        ),
        // The same words as Home: never installed, or installed but out of date.
        Busy::Idle => match s.reason.as_deref().filter(|_| s.prepared) {
            Some(reason) => (
                t("Precisa reinstalar", "Reinstall needed").into(),
                Some(sentence(reason)),
            ),
            None => (
                t("Não instalado", "Not installed").into(),
                Some(
                    t(
                        "A instalação leva uns 3 minutos num M3 Pro.",
                        "Installing takes about 3 minutes on an M3 Pro.",
                    )
                    .into(),
                ),
            ),
        },
    };

    let install_tip = t(
        "Traduz o código do disco para C++ e o compila no seu Mac, uns 3 minutos num M3 Pro.",
        "Translates the disc's code to C++ and builds it on your Mac, about 3 minutes on an M3 \
         Pro.",
    );
    let mut actions = div().flex().flex_row().gap(px(10.));
    let mut side_note: Option<String> = None;
    if idle {
        if s.disc.is_none() {
            actions = actions.child(
                ui::button("game-choose-iso", t("Escolher ISO", "Choose ISO"))
                    .primary()
                    .on_click(cx.listener(|this, _, _, cx| this.choose_iso(true, cx))),
            );
        } else {
            let tools = s.tools.ready();
            if quick {
                side_note = Some(tr!(
                    "{} desde a instalação.",
                    "{} since the installation.",
                    super::home::recorded(s.pending.functions, s.pending.programs)
                ));
                actions = actions.child(
                    ui::button("game-quick", t("Instalação rápida", "Quick Install"))
                        .primary()
                        .tooltip(t(
                            "Compila só o que o jogo gravou desde a instalação.",
                            "Builds only what the game recorded since the installation.",
                        ))
                        .disabled(!tools)
                        .on_click(cx.listener(|this, _, _, cx| this.start_prepare(true, cx))),
                );
            }
            let label = if s.prepared {
                t("Reinstalar", "Reinstall")
            } else {
                t("Instalar", "Install")
            };
            actions = actions.child(
                ui::button("game-install", label)
                    // Primary only when the game is not ready: an installed game does not need it.
                    .when(!s.ready, |b| b.primary())
                    .tooltip(install_tip)
                    .disabled(!tools)
                    .on_click(cx.listener(|this, _, _, cx| this.start_prepare(false, cx))),
            );
            if !tools {
                side_note = Some(
                    t(
                        "A instalação precisa das ferramentas listadas em Suporte.",
                        "Installing needs the tools listed in Support.",
                    )
                    .into(),
                );
            }
        }
    }
    if ran {
        let primary = busy == Busy::Preparing;
        actions = actions.child(
            ui::button(
                "game-progress",
                t("Ver progresso e log", "Progress and Log"),
            )
            .when(primary, |b| b.primary())
            .on_click(cx.listener(|this, _, window, cx| super::prepare::open(this, window, cx))),
        );
    }

    // What state the game is in on the left, what to do on the right; they stack when the
    // window is too narrow for both.
    let state = div()
        .flex()
        .flex_col()
        .min_w(px(200.))
        .child(
            div()
                .mb(px(4.))
                .text_size(px(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.muted)
                .child(label),
        )
        .child(
            div()
                .text_size(px(24.))
                .line_height(px(30.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(headline),
        )
        .children(detail.map(|d| muted(p, d).text_size(px(13.)).mt(px(2.))));
    let side = div()
        .flex()
        .flex_col()
        .items_end()
        .gap(px(10.))
        .child(actions)
        .children(side_note.map(|n| small(p, n)));
    let top = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_start()
        .justify_between()
        .gap(px(16.))
        .child(state)
        .child(side);
    let problem = s
        .disc_error
        .clone()
        .map(|error| any(note(p, Tone::Error, error).mt(px(16.)).mb(px(0.))));

    any(div().flex().flex_col().child(top).children(problem))
}

/// "the app was updated" as a sentence: capital first letter, full stop.
fn sentence(text: &str) -> String {
    let mut chars = text.chars();
    let mut out: String = chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default();
    if !out.ends_with('.') {
        out.push('.');
    }
    out
}

fn part_name(part: Part) -> &'static str {
    match part {
        Part::Game => t("Jogo instalado", "Installed game"),
        Part::ShaderCache => t("Cache de shaders", "Shader cache"),
        Part::MemoryCard => "Memory card",
        Part::SaveStates => "Save states",
        Part::Captures => t("Capturas", "Captures"),
        Part::Logs => "Logs",
        Part::Other => t("Outros", "Other"),
    }
}

/// Each part's colour, fixed to the part so it never changes when another is empty: slots 1-5
/// and 7 of the data-viz skill's categorical palette, whose adjacent pairs pass its colour-blind
/// check in every order the empty parts can leave; "Other" is neutral grey.
fn part_colour(part: Part) -> Hsla {
    rgb(match part {
        Part::Game => 0x2a78d6,
        Part::ShaderCache => 0xeb6834,
        Part::MemoryCard => 0x1baf7a,
        Part::SaveStates => 0xeda100,
        Part::Captures => 0xe87ba4,
        Part::Logs => 0x6250d6,
        Part::Other => 0xb4b4b4,
    })
    .into()
}

/// How much the launcher's files take, the lower half of the Game panel: the total in large type with the space still free on
/// the Mac beside it, a bar split into the parts (each names itself on hover) and a legend with
/// each part's size. Empty parts are left out of both.
fn storage(usage: Option<&Usage>, p: &Palette) -> AnyElement {
    let title = div()
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(p.muted)
        .child(t("ARMAZENAMENTO", "STORAGE"));
    let panel = div().flex().flex_col().child(title);
    let Some(usage) = usage else {
        return any(panel.child(muted(p, t("Medindo", "Measuring")).mt(px(8.))));
    };
    let total = usage.total();
    let parts: Vec<(Part, u64)> = usage
        .parts
        .iter()
        .copied()
        .filter(|(_, n)| *n > 0)
        .collect();

    let figure = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_baseline()
        .gap(px(8.))
        .mt(px(6.))
        .child(
            div()
                .text_size(px(24.))
                .line_height(px(30.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(bytes(total)),
        )
        .child(
            muted(
                p,
                match usage.free {
                    Some(free) => tr!(
                        "em uso · {} livres no Mac",
                        "in use · {} free on this Mac",
                        bytes(free)
                    ),
                    None => t("em uso", "in use").into(),
                },
            )
            .text_size(px(13.)),
        );

    let text = p.text;
    let segments = parts.iter().map(|&(part, n)| {
        let share = n as f32 / total.max(1) as f32;
        let tip: SharedString = format!("{}: {}", part_name(part), bytes(n)).into();
        div()
            .id(SharedString::from(format!("storage-{part:?}")))
            .h_full()
            .w(relative(share))
            // A sliver even for a few kilobytes, so every part in the legend shows on the bar.
            .min_w(px(4.))
            .bg(part_colour(part))
            .tooltip(move |window, cx| {
                let tip = tip.clone();
                Tooltip::element(move |_, _| {
                    div().text_size(px(12.)).text_color(text).child(tip.clone())
                })
                .build(window, cx)
            })
    });
    // 2-point gaps of the panel's white between the parts; the bar's ends are rounded.
    let bar = div()
        .flex()
        .flex_row()
        .gap(px(2.))
        .h(px(8.))
        .w_full()
        .mt(px(16.))
        .rounded(px(4.))
        .overflow_hidden()
        .bg(p.panel_2)
        .children(segments);

    let legend = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .gap_x(px(20.))
        .gap_y(px(6.))
        .mt(px(14.))
        .text_size(px(13.))
        .children(parts.iter().map(|&(part, n)| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.))
                .child(
                    div()
                        .flex_none()
                        .size(px(8.))
                        .rounded_full()
                        .bg(part_colour(part)),
                )
                .child(muted(p, part_name(part)))
                .child(div().text_color(p.text).child(bytes(n)))
        }));

    any(panel.child(figure).child(bar).child(legend))
}

/// What rarely changes: the ISO the game is installed from, and Uninstall.
fn advanced(this: &Launcher, p: &Palette, cx: &mut Context<Launcher>) -> AnyElement {
    let s = &this.status;
    let idle = this.backend.busy == Busy::Idle;
    let mut rows = vec![option_row(
        p,
        "game-iso",
        t("Imagem do disco", "Disc image"),
        match &s.disc {
            Some(disc) => disc.path.display().to_string(),
            None => t("Nenhum ISO escolhido", "No ISO chosen").to_string(),
        },
        t(
            "O ISO fica onde está: o launcher aponta para ele e nunca o copia nem o altera.",
            "The ISO stays where it is: the launcher points to it and never copies or changes \
             it.",
        ),
        any(ui::button(
            "game-change-iso",
            if s.disc.is_some() {
                t("Trocar ISO", "Change ISO")
            } else {
                t("Escolher ISO", "Choose ISO")
            },
        )
        .disabled(!idle)
        .on_click(cx.listener(|this, _, _, cx| this.choose_iso(false, cx)))),
    )];
    if s.installed {
        rows.push(option_row(
            p,
            "game-uninstall",
            t("Desinstalar o jogo", "Uninstall the game"),
            t(
                "Apaga o código traduzido, a compilação e o cache de shaders.",
                "Removes the translated code, the build and the shader cache.",
            ),
            t(
                "O memory card, os save states, as capturas e os ajustes ficam, e Instalar traz \
                 o jogo de volta.",
                "Your memory card, save states, captures and settings stay, and Install brings \
                 the game back.",
            ),
            any(
                ui::destructive_button(p, "game-uninstall", t("Desinstalar", "Uninstall"))
                    .disabled(!idle)
                    .on_click(cx.listener(|this, _, _, cx| this.remove_data(Removal::Game, cx))),
            ),
        ));
    }
    let summary = if s.installed {
        t("ISO, desinstalar", "ISO, uninstall")
    } else {
        "ISO"
    };
    fold(
        p,
        "game-advanced",
        Icon::Sliders,
        t("Avançado", "Advanced"),
        summary.to_string(),
        &this.game_advanced,
        |this| vec![&mut this.game_gameplay, &mut this.game_advanced],
        1,
        rows,
        cx,
    )
}

#[cfg(test)]
mod tests {
    use super::sentence;

    #[test]
    fn reasons_read_as_sentences() {
        assert_eq!(sentence("the app was updated"), "The app was updated.");
        assert_eq!(sentence("Done."), "Done.");
        assert_eq!(sentence(""), ".");
    }
}
