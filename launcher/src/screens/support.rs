//! The Support section of Settings: only foldable panels, like Video's. Logs (report a problem,
//! export them) come first; then the launcher's updates (`screens/updates.rs`); then the tools the installation needs, folded while they are all
//! there and open on their own when one is missing; then clearing the logs or every file the
//! launcher keeps in Advanced; last, Credits: who develops the app and its repository.

use gpui::{
    AnyElement, ClipboardItem, Context, FontWeight, InteractiveElement, ParentElement,
    StatefulInteractiveElement, Styled, div, img, prelude::FluentBuilder, px,
};
use gpui_component::Disableable;
use gpui_component::button::ButtonVariants;

use prep::i18n::t;
use prep::tr;

use super::settings::{Fold, fold, option_row};
use crate::app::{Launcher, Removal};
use crate::art::Icon;
use crate::state::Busy;
use crate::theme::Palette;
use crate::ui::{self, any, muted, small};
use crate::updates::REPOSITORY;

/// Who develops the app.
const DEVELOPER: &str = "Claiton Lemes";

pub fn render(this: &Launcher, p: &Palette, cx: &mut Context<Launcher>) -> Vec<AnyElement> {
    let mut out = vec![
        logs(this, p, cx),
        super::updates::panel(this, p, panels, 1, cx),
    ];
    // A missing tool stops the installation: it shows open.
    if this.status.tools.ready() {
        out.push(tools_fold(this, p, cx));
    } else {
        out.push(tools_panel(this, p, cx));
    }
    out.push(advanced(this, p, cx));
    out.push(credits(this, p, cx));
    out
}

/// The section's panels, in order: one open folds the others.
fn panels(this: &mut Launcher) -> Vec<&mut Fold> {
    vec![
        &mut this.support_logs,
        &mut this.support_updates,
        &mut this.support_tools,
        &mut this.support_advanced,
        &mut this.support_credits,
    ]
}

/// What to do when something goes wrong: Report a Problem, which fills in the form and writes the .zip (what it
/// holds is in the (i)'s tooltip); Export Logs, for sending the .zip some other way; and the logs' folder.
fn logs(this: &Launcher, p: &Palette, cx: &mut Context<Launcher>) -> AnyElement {
    let rows = vec![
        option_row(
            p,
            "support-report",
            t("Relatar um problema", "Report a problem"),
            t(
                "Algo deu errado? Abre o formulário no GitHub, já preenchido.",
                "Something wrong? Opens the form on GitHub, already filled in.",
            ),
            t(
                "Preenche o Mac, o macOS, a versão do app, o disco, os ajustes e o erro, e mostra no \
                 Finder o .zip dos logs para você arrastar. O seu nome de usuário é retirado, e o \
                 relato só é publicado quando você o envia.",
                "Fills in the Mac, macOS, the app version, the disc, the settings and the error, and \
                 shows the logs' .zip in Finder for you to drag. Your user name is taken out, and the \
                 report is only posted when you submit it.",
            ),
            any(
                crate::app::report_button("support-report", crate::report::About::Other, cx)
                    .primary(),
            ),
        ),
        option_row(
            p,
            "support-zip",
            t("Exportar os logs", "Export the logs"),
            t(
                "Salva só o .zip, para enviar de outro jeito.",
                "Saves only the .zip, to send some other way.",
            ),
            t(
                "O .zip leva os logs do launcher, da instalação e do jogo (desta sessão e da \
                 anterior), os ajustes, um resumo do Mac e os relatórios de crash do macOS da \
                 última semana.",
                "The .zip holds the launcher, installation and game logs (this session and the \
                 previous one), the settings, a summary of the Mac and the macOS crash reports \
                 from the last week.",
            ),
            any(crate::app::export_logs_button("support-export-logs", cx)),
        ),
        option_row(
            p,
            "support-open-logs",
            t("Pasta de logs", "Logs folder"),
            t("Abre a pasta no Finder.", "Opens the folder in Finder."),
            t(
                "Os logs ficam no seu Mac e só saem dele quando você os exporta e os envia.",
                "The logs stay on your Mac and only leave it when you export and send them.",
            ),
            any(ui::button(
                "support-open-logs",
                t("Abrir a pasta de logs", "Open Logs Folder"),
            )
            .on_click(cx.listener(|this, _, _, cx| this.open_logs(cx)))),
        ),
    ];
    fold(
        p,
        "support-logs",
        Icon::Logs,
        "Logs",
        t("Relatar um problema, exportar", "Report a problem, export").to_string(),
        &this.support_logs,
        panels,
        0,
        rows,
        cx,
    )
}

/// One row per tool the installation needs, with Installed or Missing on the right.
fn tool_rows(this: &Launcher, p: &Palette) -> Vec<AnyElement> {
    let tools = &this.status.tools;
    let state = |ok: bool| {
        any(div()
            .text_size(px(13.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(if ok { p.ok } else { p.error })
            .child(if ok {
                t("Instalado", "Installed")
            } else {
                t("Falta", "Missing")
            }))
    };
    let repo = t(
        "Só é preciso quando o launcher compila com o motor do repositório.",
        "Only needed when the launcher builds with the repository's engine.",
    );
    let mut rows = vec![option_row(
        p,
        "tool-clt",
        "Xcode Command Line Tools",
        t(
            "O clang, que compila o jogo.",
            "clang, which builds the game.",
        ),
        t(
            "As ferramentas de desenvolvedor da Apple para o Terminal. O macOS as instala quando \
             pedidas.",
            "Apple's developer tools for the Terminal. macOS installs them on request.",
        ),
        state(tools.clt),
    )];
    if let Some(ok) = tools.cmake {
        rows.push(option_row(
            p,
            "tool-cmake",
            "CMake",
            t("Organiza a compilação.", "Sets up the build."),
            repo,
            state(ok),
        ));
    }
    if let Some(ok) = tools.ninja {
        rows.push(option_row(
            p,
            "tool-ninja",
            "Ninja",
            t(
                "Roda os passos da compilação em paralelo.",
                "Runs the build steps in parallel.",
            ),
            repo,
            state(ok),
        ));
    }
    rows
}

fn check_again(cx: &mut Context<Launcher>) -> AnyElement {
    any(div().flex().flex_row().pt(px(8.)).child(
        ui::button("check-tools", t("Verificar de novo", "Check Again"))
            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
    ))
}

/// All the tools are there: a folded panel that says so.
fn tools_fold(this: &Launcher, p: &Palette, cx: &mut Context<Launcher>) -> AnyElement {
    let mut rows = tool_rows(this, p);
    rows.push(check_again(cx));
    fold(
        p,
        "support-tools",
        Icon::Wrench,
        t("Ferramentas", "Tools"),
        t("Tudo instalado", "All installed").to_string(),
        &this.support_tools,
        panels,
        2,
        rows,
        cx,
    )
}

/// How to get what is missing: the Command Line Tools' own installer, and the Homebrew command
/// for the rest (click to copy). Also under Home's tools note.
pub fn install_help(this: &Launcher, p: &Palette, cx: &mut Context<Launcher>) -> Vec<AnyElement> {
    let tools = &this.status.tools;
    let mut body: Vec<AnyElement> = Vec::new();
    if !tools.clt {
        body.push(any(div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(10.))
            .pt(px(8.))
            .child(
                ui::button(
                    "install-clt",
                    t(
                        "Instalar as Command Line Tools",
                        "Install the Command Line Tools",
                    ),
                )
                .primary()
                .on_click(cx.listener(|this, _, _, cx| {
                    let result = crate::tools::install_clt().map_err(|e| e.to_string());
                    this.attempt(result, cx);
                })),
            )
            .child(small(
                p,
                t(
                    "Abre o instalador do macOS. Depois clique em Verificar de novo.",
                    "Opens the macOS installer. Then click Check Again.",
                ),
            ))));
    }
    if !tools.brew_command.is_empty() {
        let command = tools.brew_command.clone();
        body.push(any(div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .pt(px(10.))
            .text_size(px(13.))
            .child(t(
                "Com o Homebrew (brew.sh), rode no Terminal:",
                "With Homebrew (brew.sh), run in Terminal:",
            ))
            .child(
                div()
                    .id("brew")
                    .font_family(ui::MONO)
                    .text_size(px(12.))
                    .bg(p.panel_2)
                    .border_1()
                    .border_color(p.line)
                    .rounded(px(5.))
                    .px(px(6.))
                    .py(px(2.))
                    .cursor_pointer()
                    .map(|chip| ui::pad_focus(chip, p.line))
                    .child(command.clone())
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(command.clone()))
                    }),
            )
            .child(small(p, t("(clique para copiar)", "(click to copy)")))));
    }
    body
}

/// A tool is missing: the panel shows open, with the way to install what is missing.
fn tools_panel(this: &Launcher, p: &Palette, cx: &mut Context<Launcher>) -> AnyElement {
    let mut body: Vec<AnyElement> = vec![any(muted(
        p,
        t(
            "A instalação compila o jogo no seu Mac e precisa destas ferramentas.",
            "Installing builds the game on your Mac and needs these tools.",
        ),
    )
    .text_size(px(13.))
    .mb(px(4.)))];
    body.extend(tool_rows(this, p));
    body.extend(install_help(this, p, cx));
    body.push(check_again(cx));

    any(div()
        .flex()
        .flex_col()
        .bg(p.panel)
        .rounded(px(14.))
        .px(px(22.))
        .py(px(18.))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.))
                .mb(px(8.))
                .child(
                    img(crate::art::icon(Icon::Wrench, crate::art::Shade::Muted))
                        .flex_none()
                        .size(px(16.)),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.muted)
                        .child(t("FERRAMENTAS", "TOOLS")),
                ),
        )
        .children(body))
}

/// What is rarely needed and cannot be undone: clearing the logs, and deleting everything the
/// launcher keeps.
fn advanced(this: &Launcher, p: &Palette, cx: &mut Context<Launcher>) -> AnyElement {
    let running = this.backend.busy != Busy::Idle;
    let root = this.backend.root.display().to_string();
    let root = match std::env::var("HOME") {
        Ok(home) if !home.is_empty() && root.starts_with(&home) => {
            format!("~{}", &root[home.len()..])
        }
        _ => root,
    };
    let rows = vec![
        option_row(
            p,
            "support-clear-logs",
            t("Limpar os logs", "Clear the logs"),
            t(
                "Os das sessões anteriores; o desta sessão fica.",
                "Those of earlier sessions; this session's log stays.",
            ),
            t(
                "Apaga os logs da instalação e do jogo e os de sessões anteriores. Se for relatar \
                 um problema, exporte os logs antes.",
                "Removes the installation and game logs and those of earlier sessions. If you \
                 are about to report a problem, export the logs first.",
            ),
            any(
                ui::destructive_button(p, "support-clear-logs", t("Limpar", "Clear"))
                    .disabled(running)
                    .on_click(cx.listener(|this, _, _, cx| this.remove_data(Removal::Logs, cx))),
            ),
        ),
        option_row(
            p,
            "support-delete-all",
            t("Apagar todos os dados", "Delete all data"),
            tr!(
                "Tudo em {}, mais o cache de shaders. O seu ISO fica.",
                "Everything in {}, plus the shader cache. Your ISO stays.",
                root
            ),
            t(
                "Leva o jogo instalado, o memory card com os seus saves, os save states, as \
                 capturas, os backups, os ajustes e os logs. Não dá para desfazer.",
                "Takes the installed game, the memory card with your saves, save states, \
                 captures, backups, settings and logs. This cannot be undone.",
            ),
            any(
                ui::destructive_button(p, "support-delete-all", t("Apagar tudo", "Delete All"))
                    .disabled(running)
                    .on_click(
                        cx.listener(|this, _, _, cx| this.remove_data(Removal::Everything, cx)),
                    ),
            ),
        ),
    ];
    fold(
        p,
        "support-advanced",
        Icon::Sliders,
        t("Avançado", "Advanced"),
        t("Limpar logs, apagar dados", "Clear logs, delete data").to_string(),
        &this.support_advanced,
        panels,
        3,
        rows,
        cx,
    )
}

/// Who develops the app, also on the folded panel's line, and the repository.
fn credits(this: &Launcher, p: &Palette, cx: &mut Context<Launcher>) -> AnyElement {
    let rows = vec![
        // As `option_row`, without its (i): there is nothing more to say.
        any(div()
            .flex()
            .flex_col()
            .gap(px(3.))
            .py(px(10.))
            .child(div().text_size(px(14.)).child(DEVELOPER))
            .child(small(p, t("Desenvolvedor", "Developer")))),
        option_row(
            p,
            "support-repository",
            t("Repositório", "Repository"),
            t(
                "O código, as versões novas e os relatos de problemas.",
                "The code, new versions and problem reports.",
            ),
            REPOSITORY,
            any(
                ui::button("support-repository", t("Abrir no GitHub", "Open on GitHub"))
                    .on_click(|_, _, cx| cx.open_url(REPOSITORY)),
            ),
        ),
    ];
    fold(
        p,
        "support-credits",
        Icon::Info,
        t("Créditos", "Credits"),
        tr!("Desenvolvido por {DEVELOPER}", "Developed by {DEVELOPER}"),
        &this.support_credits,
        panels,
        4,
        rows,
        cx,
    )
}
