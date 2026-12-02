//! The Memory card screen (#41): the saves on the slot 1 card, backup, import and
//! export in PCSX2's format, import of a single GT4 save from a save tool's file
//! (#179), and the list of backups with restore, delete and the limit on the automatic ones
//! (#181). Laid out by importance like Video (#180):
//! the card with a drawing of it, Back Up and Import Save on top; Saves, Backups and Advanced
//! (replace, export, the file) in foldable panels.
//!
//! The screen's state is in [`State`], kept in `Launcher::card`. The GT4 save editor's panel
//! (#227) is in [`gt4`].

mod gt4;

use std::path::PathBuf;

use gpui::{
    AnyElement, Context, ElementId, FontWeight, ParentElement, SharedString, Styled, Window, div,
    img, prelude::FluentBuilder, px, relative,
};
use gpui_component::Disableable;
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::menu::{DropdownMenu, PopupMenuItem};
use rfd::{AsyncFileDialog, AsyncMessageDialog, MessageButtons, MessageDialogResult, MessageLevel};

use prep::i18n::t;
use prep::tr;

use super::settings::{Fold, fold, option_row};
use crate::app::Launcher;
use crate::art::{Icon, Shade};
use crate::memcard::{self, Backup, Card, Kind, Save, SaveDir, savefile};
use crate::settings::CARD_BACKUPS;
use crate::state::{Busy, CardFiles, CardState};
use crate::theme::{Palette, Tone};
use crate::ui::{self, any, muted, note, small};

/// The GT4 serials whose saves read as "Gran Turismo 4".
const GT4: [&str; 2] = ["SCUS-97328", "SCES-51719"];
fn filter() -> &'static str {
    t("Memory card do PCSX2", "PCSX2 memory card")
}

/// The screen's own state.
pub struct State {
    /// `None` until the first read: the screen shows a reading message. Later reads keep
    /// the last one on screen until they finish.
    card: Option<CardState>,
    backups: Vec<Backup>,
    /// The result of the last action that succeeded.
    message: Option<SharedString>,
    /// Reads, backups, imports and exports running: the buttons wait for them.
    working: u32,
    /// The GT4 save on the card for the editor: `None` without one, `Err` when it cannot be
    /// edited.
    gt4: Option<Result<gt4::Editor, String>>,
    /// The disc's license tests, read once.
    licenses: Option<Result<Vec<memcard::gt4::License>, String>>,
    /// The player's name field, made at the first render with a window, and the name last put
    /// in it from the save (typing does not put it back).
    name_input: Option<gpui::Entity<gpui_component::input::InputState>>,
    name_subscription: Option<gpui::Subscription>,
    name_shown: String,
    /// The four panels start folded and at most one is open; they go back to folded when the
    /// launcher restarts.
    saves_panel: Fold,
    gt4_panel: Fold,
    backups_panel: Fold,
    advanced_panel: Fold,
}

/// The screen's foldable panels, in order: opening one folds the others.
fn panels(this: &mut Launcher) -> Vec<&mut Fold> {
    let card = &mut this.card;
    vec![
        &mut card.saves_panel,
        &mut card.gt4_panel,
        &mut card.backups_panel,
        &mut card.advanced_panel,
    ]
}

impl Default for State {
    fn default() -> State {
        State {
            card: None,
            backups: Vec::new(),
            message: None,
            working: 0,
            gt4: None,
            licenses: None,
            name_input: None,
            name_subscription: None,
            name_shown: String::new(),
            saves_panel: Fold::default(),
            gt4_panel: Fold::default(),
            backups_panel: Fold::default(),
            advanced_panel: Fold::default(),
        }
    }
}

/// Called when the tab opens.
pub fn on_enter(this: &mut Launcher, cx: &mut Context<Launcher>) {
    run(this, cx, |_| None);
}

/// Called when the game closes: the game may have written to the card.
pub fn on_game_exit(this: &mut Launcher, cx: &mut Context<Launcher>) {
    run(this, cx, |_| None);
}

/// Runs `job` on the background executor and re-reads the card and the backups there too: the
/// card is 8 MiB and a backup copies it, so nothing here blocks the window. Then shows the
/// result: the message on the card or the error on the red banner. A `job` that returns `None`
/// only reads.
fn run(
    this: &mut Launcher,
    cx: &mut Context<Launcher>,
    job: impl FnOnce(&CardFiles) -> Option<Result<String, String>> + Send + 'static,
) {
    this.card.working += 1;
    let files = this.backend.card_files();
    let need_licenses = !matches!(this.card.licenses, Some(Ok(_)));
    let task = cx.background_executor().spawn(async move {
        let result = job(&files);
        let save = files.read_gt4();
        // The disc is read only for a card with a GT4 save.
        let licenses = (need_licenses && matches!(save, Ok(Some(_)))).then(|| files.licenses());
        (result, files.status(), files.backups(), save, licenses)
    });
    cx.spawn(async move |this, cx| {
        let (result, card, backups, save, licenses) = task.await;
        let _ = this.update(cx, |this, cx| {
            this.card.working -= 1;
            this.card.card = Some(card);
            this.card.backups = backups;
            gt4::update(&mut this.card, save);
            if licenses.is_some() {
                this.card.licenses = licenses;
            }
            match result {
                None => cx.notify(),
                Some(result) => {
                    this.card.message = None;
                    let result = result.map(|message| this.card.message = Some(message.into()));
                    this.attempt(result, cx);
                }
            }
        });
    })
    .detach();
    cx.notify();
}

fn backup(this: &mut Launcher, cx: &mut Context<Launcher>) {
    run(this, cx, |files| {
        Some(files.backup().map(|made| {
            let name = made.path.file_name().unwrap_or_default().to_string_lossy();
            let date = backup_date(&name).unwrap_or_else(|| name.to_string());
            if made.new {
                tr!("Backup feito: {date}.", "Backup made: {date}.")
            } else {
                tr!(
                    "O card não mudou desde o último backup ({date}): nada foi copiado.",
                    "The card has not changed since the last backup ({date}): nothing was copied."
                )
            }
        }))
    });
}

/// The game must be closed to swap the card: it writes the card while it runs.
fn closed(this: &mut Launcher, cx: &mut Context<Launcher>) -> bool {
    if this.backend.busy == Busy::Playing {
        this.attempt(
            Err(t(
                "feche o jogo antes de trocar o memory card",
                "close the game before changing the memory card",
            )
            .into()),
            cx,
        );
        return false;
    }
    true
}

fn import(this: &mut Launcher, path: PathBuf, cx: &mut Context<Launcher>) {
    if !closed(this, cx) {
        return;
    }
    run(this, cx, move |files| {
        Some(files.import(&path, Kind::Card).map(|saved| match saved {
            Some(saved) => tr!(
                "Card importado. O anterior ficou em {}.",
                "Card imported. The previous one is in {}.",
                saved.display()
            ),
            None => t("Card importado.", "Card imported.").into(),
        }))
    });
}

fn choose_import(cx: &mut Context<Launcher>) {
    let dialog = AsyncFileDialog::new()
        .set_title(t(
            "Importar memory card do PCSX2",
            "Import a PCSX2 memory card",
        ))
        .add_filter(filter(), &["ps2"]);
    cx.spawn(async move |this, cx| {
        let Some(file) = dialog.pick_file().await else {
            return;
        };
        let path = file.path().to_path_buf();
        // Without a card there is nothing to lose; with a card, asks before swapping.
        let Ok(exists) = this.update(cx, |this, _| this.backend.layout().memcard().is_file())
        else {
            return;
        };
        if exists {
            let name = file.file_name();
            let question = tr!(
                "Trocar o memory card atual por {name}? O atual vira um backup antes.",
                "Replace the current memory card with {name}? The current one is backed up first."
            );
            if !confirm(
                t("Importar memory card", "Import Memory Card"),
                question,
                t("Importar", "Import"),
            )
            .await
            {
                return;
            }
        }
        let _ = this.update(cx, |this, cx| import(this, path, cx));
    })
    .detach();
}

fn import_saves(this: &mut Launcher, saves: Vec<SaveDir>, cx: &mut Context<Launcher>) {
    if !closed(this, cx) {
        return;
    }
    run(this, cx, move |files| {
        let names = saves
            .iter()
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        Some(files.import_saves(&saves).map(|saved| match saved {
            Some(saved) => tr!(
                "Save importado: {names}. O card anterior ficou em {}.",
                "Save imported: {names}. The previous card is in {}.",
                saved.display()
            ),
            None => tr!("Save importado: {names}.", "Save imported: {names}."),
        }))
    });
}

/// Picks a save file, reads it off the interface thread, keeps the GT4 directories and
/// asks before replacing a save that is already on the card.
fn choose_save(cx: &mut Context<Launcher>) {
    let dialog = AsyncFileDialog::new()
        .set_title(t("Importar save do GT4", "Import a GT4 Save"))
        .add_filter(t("Save de PS2", "PS2 save"), &savefile::EXTENSIONS);
    cx.spawn(async move |this, cx| {
        let Some(file) = dialog.pick_file().await else {
            return;
        };
        let path = file.path().to_path_buf();
        let read = cx
            .background_executor()
            .spawn(async move { savefile::read(&path).and_then(savefile::for_installed_game) })
            .await;
        let saves = match read {
            Ok(saves) => saves,
            Err(error) => {
                let _ = this.update(cx, |this, cx| this.attempt(Err(error), cx));
                return;
            }
        };
        let Ok(taken) = this.update(cx, |this, _| {
            let on_card = this.card.card.as_ref().and_then(|c| c.card.as_ref());
            saves
                .iter()
                .filter(|save| on_card.is_some_and(|c| c.saves.iter().any(|s| s.name == save.name)))
                .map(|save| save.name.clone())
                .collect::<Vec<_>>()
        }) else {
            return;
        };
        if !taken.is_empty() {
            let names = taken.join(", ");
            let question = tr!(
                "O card já tem {names}. Trocar pelo save de {}? O card atual vira um backup antes.",
                "The card already has {names}. Replace it with the save from {}? The current card is backed up first.",
                file.file_name()
            );
            if !confirm(t("Importar save", "Import Save"), question, t("Trocar", "Replace")).await {
                return;
            }
        }
        let _ = this.update(cx, |this, cx| import_saves(this, saves, cx));
    })
    .detach();
}

/// Asks with the `ok` and Cancel buttons; `true` if `ok` was chosen.
pub(crate) async fn confirm(title: &str, question: String, ok: &str) -> bool {
    AsyncMessageDialog::new()
        .set_level(MessageLevel::Warning)
        .set_title(title)
        .set_description(question)
        .set_buttons(MessageButtons::OkCancelCustom(
            ok.into(),
            t("Cancelar", "Cancel").into(),
        ))
        .show()
        .await
        == MessageDialogResult::Custom(ok.into())
}

fn choose_export(cx: &mut Context<Launcher>) {
    let dialog = AsyncFileDialog::new()
        .set_title(t("Exportar memory card", "Export Memory Card"))
        .set_file_name("Gran Turismo 4.ps2")
        .add_filter(filter(), &["ps2"]);
    cx.spawn(async move |this, cx| {
        let Some(file) = dialog.save_file().await else {
            return;
        };
        let path = file.path().to_path_buf();
        let _ = this.update(cx, |this, cx| {
            run(this, cx, move |files| {
                Some(files.export(&path).map(|()| {
                    tr!(
                        "Card exportado para {}.",
                        "Card exported to {}.",
                        path.display()
                    )
                }))
            });
        });
    })
    .detach();
}

/// Asks before swapping the card for the backup.
fn confirm_restore(backup: &Backup, cx: &mut Context<Launcher>) {
    let (date, path) = (date_of(backup), backup.path.clone());
    cx.spawn(async move |this, cx| {
        let question = tr!(
            "Trocar o memory card atual pelo backup de {date}? O atual vira um backup antes.",
            "Replace the current memory card with the backup from {date}? The current one is \
             backed up first."
        );
        if !confirm(
            t("Restaurar backup", "Restore Backup"),
            question,
            t("Restaurar", "Restore"),
        )
        .await
        {
            return;
        }
        let _ = this.update(cx, |this, cx| {
            if !closed(this, cx) {
                return;
            }
            run(this, cx, move |files| {
                Some(
                    files
                        .import(&path, Kind::Restore)
                        .map(|_| tr!("{date} restaurado.", "{date} restored.")),
                )
            });
        });
    })
    .detach();
}

/// Asks, then moves the backup to the Trash: the player can still take it back from there.
fn confirm_delete(backup: &Backup, cx: &mut Context<Launcher>) {
    let (date, path) = (date_of(backup), backup.path.clone());
    cx.spawn(async move |this, cx| {
        let question = tr!(
            "Mover o backup de {date} para a Lixeira?",
            "Move the backup from {date} to the Trash?"
        );
        if !confirm(
            t("Excluir backup", "Delete Backup"),
            question,
            t("Mover para a Lixeira", "Move to Trash"),
        )
        .await
        {
            return;
        }
        let _ = this.update(cx, |this, cx| {
            run(this, cx, move |_| {
                Some(memcard::trash(&path).map(|()| {
                    tr!(
                        "Backup de {date} movido para a Lixeira.",
                        "Backup from {date} moved to the Trash."
                    )
                }))
            });
        });
    })
    .detach();
}

/// Saves the limit on the automatic backups and, when it went down, drops the ones past it.
fn set_limit(this: &mut Launcher, keep: Option<u32>, cx: &mut Context<Launcher>) {
    let mut next = this.backend.settings.clone();
    next.card_backups = keep;
    if let Err(error) = this.backend.save_settings(next) {
        this.attempt(Err(error), cx);
        return;
    }
    run(this, cx, |files| match files.prune() {
        Ok(0) => None,
        Ok(n) => Some(Ok(tr!(
            "{n} backups automáticos antigos foram apagados.",
            "{n} old automatic backups were deleted."
        ))),
        Err(error) => Some(Err(error)),
    });
}

fn limit_label(keep: Option<u32>) -> String {
    match keep {
        Some(n) => n.to_string(),
        None => t("Todos", "All").into(),
    }
}

/// The menu with the limit's choices, like Video's resolution menu.
fn limit_menu(keep: Option<u32>, cx: &mut Context<Launcher>) -> AnyElement {
    let launcher = cx.entity();
    let current = limit_label(keep);
    any(Button::new("card-limit")
        .accessibility_label(tr!(
            "Backups automáticos guardados: {current}",
            "Automatic backups kept: {current}"
        ))
        .rounded(px(9.))
        .h(px(34.))
        .pl(px(14.))
        .pr(px(10.))
        .min_w(px(90.))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(10.))
                .w_full()
                .child(div().text_size(px(14.)).child(current))
                .child(img(crate::art::icon(Icon::Open, Shade::Muted)).size(px(15.))),
        )
        .dropdown_menu(move |menu, _, _| {
            let mut menu = menu.min_w(px(140.));
            for choice in CARD_BACKUPS {
                let launcher = launcher.clone();
                let chosen = choice == keep;
                menu = menu.item(
                    PopupMenuItem::element(move |_, _| {
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(10.))
                            .w_full()
                            .child(div().flex_none().size(px(15.)).when(chosen, |slot| {
                                slot.child(
                                    img(crate::art::icon(Icon::Check, Shade::Ink)).size(px(15.)),
                                )
                            }))
                            .child(div().flex_1().child(limit_label(choice)))
                    })
                    .on_click(move |_, _, cx| {
                        launcher.update(cx, |this, cx| set_limit(this, choice, cx));
                    }),
                );
            }
            menu
        }))
}

/// Opens Finder on the card file.
fn reveal(this: &mut Launcher, cx: &mut Context<Launcher>) {
    let path = this.backend.layout().memcard();
    let result = std::process::Command::new("open")
        .arg("-R")
        .arg(&path)
        .spawn()
        .map(|_| ())
        .map_err(|error| {
            tr!(
                "o Finder não abriu: {error}",
                "Finder did not open: {error}"
            )
        });
    this.attempt(result, cx);
}

/// The section in the order of use, like Video: the card itself on top (the drawing, what is on
/// it, how full it is, and the two actions most players need: back up and import a save), then
/// the saves, then the backups and the whole-card tools folded with a line saying what is there.
pub fn render(
    this: &mut Launcher,
    p: &Palette,
    window: &mut Window,
    cx: &mut Context<Launcher>,
) -> Vec<AnyElement> {
    gt4::name_field(this, window, cx);
    let playing = this.backend.busy == Busy::Playing;
    let state = &this.card;
    let mut out: Vec<AnyElement> = Vec::new();
    if let Some(message) = &state.message {
        out.push(any(note(p, Tone::Ok, message.clone()).my(px(0.))));
    }
    if playing {
        out.push(any(note(
            p,
            Tone::Info,
            t(
                "O jogo está aberto: feche-o para importar ou restaurar um card.",
                "The game is open: close it to import or restore a card.",
            ),
        )
        .my(px(0.))));
    }
    out.push(hero(state, playing, p, cx));
    if let Some(card) = state
        .card
        .as_ref()
        .and_then(|c| c.card.as_ref())
        .filter(|c| c.formatted && !c.saves.is_empty())
    {
        out.push(saves(state, card, p, cx));
    }
    out.extend(gt4::panel(state, playing, p, cx));
    out.push(backups(
        state,
        this.backend.settings.card_backups,
        playing,
        p,
        cx,
    ));
    out.push(advanced(state, playing, p, cx));
    out
}

/// The card's own panel: the drawing on the left (with the Gran Turismo label when a GT4 save is
/// on it, faded when there is no card), and on the right what is on the card in one line, the
/// space it takes, Back Up and Import Save, and when the last backup was made.
fn hero(state: &State, playing: bool, p: &Palette, cx: &mut Context<Launcher>) -> AnyElement {
    let working = state.working > 0;
    let read = state.card.as_ref();
    let exists = read.is_some_and(|c| c.exists);
    let card = read
        .filter(|c| c.error.is_none())
        .and_then(|c| c.card.as_ref());
    let formatted = card.filter(|c| c.formatted);
    let gt4 = formatted.is_some_and(|c| c.saves.iter().any(is_gt4));

    let mut problem: Option<AnyElement> = None;
    let (headline, detail): (String, Option<String>) = match read {
        None => (t("Lendo o card", "Reading the card").into(), None),
        Some(s) if !s.exists => (
            t("Nenhum memory card ainda", "No memory card yet").into(),
            Some(
                t(
                    "O jogo cria um quando você salvar. Importar um save também cria.",
                    "The game creates one when you save. Importing a save also creates one.",
                )
                .into(),
            ),
        ),
        Some(s) if s.error.is_some() => {
            problem = s
                .error
                .clone()
                .map(|error| any(note(p, Tone::Error, error).mb(px(0.))));
            (
                t("O card não pôde ser lido", "The card could not be read").into(),
                None,
            )
        }
        Some(_) => match formatted {
            None => (
                t("Card não formatado", "Card not formatted").into(),
                Some(
                    t(
                        "O GT4 oferece formatar quando você salvar.",
                        "GT4 offers to format it when you save.",
                    )
                    .into(),
                ),
            ),
            Some(c) if c.saves.is_empty() => (
                t("Card vazio", "Empty card").into(),
                Some(t("Formatado e sem saves.", "Formatted, with no saves.").into()),
            ),
            Some(c) => (
                count(c.saves.len(), "save", "saves"),
                c.saves.iter().max_by_key(|s| epoch(&s.modified)).map(|s| {
                    tr!(
                        "Último save em {}",
                        "Last saved on {}",
                        short_date(&s.modified)
                    )
                }),
            ),
        },
    };

    let last_backup = match state.backups.first() {
        Some(backup) => tr!("Último backup: {}", "Last backup: {}", date_of(backup)),
        None => t("Nenhum backup ainda", "No backups yet").into(),
    };

    let actions = div()
        .flex()
        .flex_row()
        .gap(px(10.))
        .child(
            ui::button("card-backup", t("Fazer backup", "Back Up"))
                .primary()
                .disabled(!exists || working)
                .on_click(cx.listener(|this, _, _, cx| backup(this, cx))),
        )
        .child(
            ui::button("card-save", t("Importar save", "Import Save"))
                .tooltip(t(
                    "Um save do GT4 americano: .psu, .max, .cbs, .xps, .sps ou de outro card \
                     .ps2. O card atual vira um backup antes.",
                    "A US GT4 save: .psu, .max, .cbs, .xps, .sps or from another .ps2 card. \
                     The current card is backed up first.",
                ))
                .disabled(playing || working)
                .on_click(cx.listener(|_, _, _, cx| choose_save(cx))),
        );

    // What is on the card on the left, what to do with it on the right; they stack when the
    // window is too narrow for both.
    let status = div()
        .flex()
        .flex_col()
        .min_w(px(200.))
        .child(
            div()
                .mb(px(4.))
                .text_size(px(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.muted)
                .child(t("SLOT 1", "SLOT 1")),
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
        .child(small(p, last_backup));
    let top = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_start()
        .justify_between()
        .gap(px(16.))
        .child(status)
        .child(side);

    let info = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .child(top)
        .children(problem)
        .children(formatted.map(|c| meter(c, p)));

    any(div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(32.))
        .bg(p.panel)
        .rounded(px(14.))
        .px(px(30.))
        .py(px(26.))
        .child(illustration(exists && read.is_some(), gt4))
        .child(info))
}

/// The card's drawing at 120 x 160 points. A GT4 save puts the series logo on its label; with no
/// card it fades, an empty slot.
fn illustration(present: bool, gt4: bool) -> gpui::Div {
    div()
        .relative()
        .flex_none()
        .w(px(120.))
        .h(px(160.))
        .when(!present, |d| d.opacity(0.3))
        .child(
            img(crate::art::memory_card())
                .absolute()
                .top_0()
                .left_0()
                .w(px(120.))
                .h(px(160.)),
        )
        .when(gt4, |d| {
            // The label recess spans 15-105 x 73-132 points of the drawing, and its dark colour is
            // the label's background: the logo goes on it all in white, centred.
            d.child(
                div()
                    .absolute()
                    .left(px(15.))
                    .top(px(73.))
                    .w(px(90.))
                    .h(px(59.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(ui::logo_white(24.)),
            )
        })
}

/// How full the card is: the bar across the panel, the space used under its left end and the
/// space free under its right end.
fn meter(card: &Card, p: &Palette) -> gpui::Div {
    let used: u32 = card.saves.iter().map(|s| s.kib).sum();
    let total = (used + card.free_kib).max(1);
    let share = used as f32 / total as f32;
    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .mt(px(24.))
        .child(
            div()
                .h(px(6.))
                .w_full()
                .rounded(px(3.))
                .bg(p.panel_2)
                .child(
                    div()
                        .h_full()
                        .rounded(px(3.))
                        .bg(p.ink)
                        // A sliver even for a small save, so the bar shows something is there.
                        .w(relative(if used > 0 { share.max(0.02) } else { 0. })),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .justify_between()
                .gap(px(12.))
                .text_size(px(13.))
                .child(tr!("{} usados", "{} used", kib(used)))
                .child(muted(
                    p,
                    tr!("{} livres de 8 MiB", "{} free of 8 MiB", kib(card.free_kib)),
                )),
        )
}

/// The saves on the card, newest first. A GT4 save reads as the game's name with its directory
/// under it; other games' saves show the directory.
fn saves(state: &State, card: &Card, p: &Palette, cx: &mut Context<Launcher>) -> AnyElement {
    let mut list: Vec<&Save> = card.saves.iter().collect();
    list.sort_by_key(|s| std::cmp::Reverse(epoch(&s.modified)));
    let used: u32 = card.saves.iter().map(|s| s.kib).sum();
    let rows = list.into_iter().map(|save| save_row(save, p)).collect();
    fold(
        p,
        "card-saves",
        Icon::Save,
        "Saves",
        format!(
            "{} · {}",
            count(card.saves.len(), "save", "saves"),
            kib(used)
        ),
        &state.saves_panel,
        panels,
        0,
        rows,
        cx,
    )
}

fn save_row(save: &Save, p: &Palette) -> AnyElement {
    let (title, sub) = if is_gt4(save) {
        ("Gran Turismo 4".to_string(), Some(save.name.clone()))
    } else {
        (save.name.clone(), None)
    };
    any(list_row()
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(px(2.))
                .child(div().text_size(px(14.)).truncate().child(title))
                .children(sub.map(|s| small(p, s).truncate())),
        )
        .child(muted(p, short_date(&save.modified)).text_size(px(13.)))
        .child(
            muted(p, kib(save.kib))
                .text_size(px(13.))
                .w(px(70.))
                .flex()
                .justify_end(),
        ))
}

/// The backups, newest first, each with Restore and Delete, under the limit on the automatic
/// ones; folded, its line says how many, the space they take and the latest.
fn backups(
    state: &State,
    keep: Option<u32>,
    playing: bool,
    p: &Palette,
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let working = state.working > 0;
    let bytes: u64 = state.backups.iter().map(|b| b.bytes).sum();
    let summary = match state.backups.first() {
        None => t("Nenhum", "None").to_string(),
        Some(latest) => tr!(
            "{} · {} · último em {}",
            "{} · {} · latest {}",
            count(state.backups.len(), "backup", "backups"),
            kib(u32::try_from(bytes / 1024).unwrap_or(u32::MAX)),
            date_of(latest)
        ),
    };
    let mut rows: Vec<AnyElement> = vec![option_row(
        p,
        "card-limit",
        t("Backups automáticos", "Automatic backups"),
        t(
            "Quantos guardar. Os mais antigos são apagados.",
            "How many to keep. The oldest are deleted.",
        ),
        t(
            "Importar um save, trocar o card ou restaurar um backup sempre guarda o card atual \
             aqui antes. Esses backups automáticos ficam até o limite; os que você faz com \
             Fazer backup não contam e só saem quando você os exclui. Um card igual ao último \
             backup não é copiado de novo.",
            "Importing a save, replacing the card or restoring a backup always keeps the current \
             card here first. These automatic backups are kept up to the limit; the ones you \
             make with Back Up do not count and go only when you delete them. A card that is \
             the same as the last backup is not copied again.",
        ),
        limit_menu(keep, cx),
    )];
    if state.backups.is_empty() {
        rows.push(any(
            muted(p, t("Nenhum backup ainda.", "No backups yet.")).py(px(8.))
        ));
    }
    for backup in &state.backups {
        let restore = backup.clone();
        let delete = backup.clone();
        rows.push(any(list_row()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(div().text_size(px(14.)).truncate().child(date_of(backup)))
                    .child(small(p, kind_label(backup.kind)).truncate()),
            )
            .child(
                muted(p, count(backup.saves, "save", "saves"))
                    .text_size(px(13.))
                    .w(px(70.)),
            )
            .child(
                ui::button(
                    ElementId::Name(format!("restore-{}", backup.name).into()),
                    t("Restaurar", "Restore"),
                )
                .disabled(playing || working)
                .on_click(cx.listener(move |_, _, _, cx| confirm_restore(&restore, cx))),
            )
            .child(
                ui::destructive_button(
                    p,
                    ElementId::Name(format!("delete-{}", backup.name).into()),
                    t("Excluir", "Delete"),
                )
                .disabled(working)
                .on_click(cx.listener(move |_, _, _, cx| confirm_delete(&delete, cx))),
            )));
    }
    fold(
        p,
        "card-backups",
        Icon::History,
        "Backups",
        summary,
        &state.backups_panel,
        panels,
        2,
        rows,
        cx,
    )
}

/// What made the backup, under its date.
fn kind_label(kind: Option<Kind>) -> &'static str {
    match kind {
        None => t("Manual", "Manual"),
        Some(Kind::Save) => t(
            "Automático, antes de importar um save",
            "Automatic, before importing a save",
        ),
        Some(Kind::Card) => t(
            "Automático, antes de trocar o card",
            "Automatic, before replacing the card",
        ),
        Some(Kind::Restore) => t(
            "Automático, antes de restaurar um backup",
            "Automatic, before restoring a backup",
        ),
        Some(Kind::Edit) => t(
            "Automático, antes de editar o save do GT4",
            "Automatic, before editing the GT4 save",
        ),
    }
}

/// The backup's date from its name, or the name when it has another shape.
fn date_of(backup: &Backup) -> String {
    backup_date(&backup.name).unwrap_or_else(|| backup.name.clone())
}

/// The whole card as a file: replace it with a PCSX2 card, export it, find it in Finder.
fn advanced(state: &State, playing: bool, p: &Palette, cx: &mut Context<Launcher>) -> AnyElement {
    let working = state.working > 0;
    let exists = state.card.as_ref().is_some_and(|c| c.exists);
    let path = state
        .card
        .as_ref()
        .map(|c| c.path.display().to_string())
        .unwrap_or_default();
    let rows = vec![
        option_row(
            p,
            "card-import",
            t("Trocar o card inteiro", "Replace the whole card"),
            t(
                "Usa um card do PCSX2 no lugar deste.",
                "Uses a PCSX2 card in place of this one.",
            ),
            t(
                "Um arquivo .ps2 de 8 MiB com ECC, como o PCSX2 grava. O card atual vira um \
                 backup antes.",
                "An 8 MiB .ps2 file with ECC, as PCSX2 writes it. The current card is backed \
                 up first.",
            ),
            any(ui::button("card-import", t("Escolher .ps2", "Choose .ps2"))
                .disabled(playing || working)
                .on_click(cx.listener(|_, _, _, cx| choose_import(cx)))),
        ),
        option_row(
            p,
            "card-export",
            t("Exportar o card", "Export the card"),
            t(
                "Salva uma cópia .ps2 com todos os saves.",
                "Saves a .ps2 copy with every save.",
            ),
            t(
                "A cópia sai no formato do PCSX2 (8 MiB com ECC) e abre no PCSX2 ou em outro Mac.",
                "The copy is in PCSX2's format (8 MiB with ECC) and opens in PCSX2 or on \
                 another Mac.",
            ),
            any(ui::button("card-export", t("Exportar", "Export"))
                .disabled(!exists || working)
                .on_click(cx.listener(|_, _, _, cx| choose_export(cx)))),
        ),
        option_row(
            p,
            "card-file",
            t("Arquivo do card", "Card file"),
            path,
            t(
                "O arquivo que o jogo lê e grava, no formato do PCSX2.",
                "The file the game reads and writes, in PCSX2's format.",
            ),
            any(
                ui::button("card-reveal", t("Mostrar no Finder", "Show in Finder"))
                    .disabled(!exists)
                    .on_click(cx.listener(|this, _, _, cx| reveal(this, cx))),
            ),
        ),
    ];
    fold(
        p,
        "card-advanced",
        Icon::Sliders,
        t("Avançado", "Advanced"),
        t("Trocar, exportar, arquivo", "Replace, export, file").to_string(),
        &state.advanced_panel,
        panels,
        3,
        rows,
        cx,
    )
}

fn is_gt4(save: &Save) -> bool {
    GT4.iter().any(|serial| save.name.contains(serial))
}

/// `1 save`, `3 saves`.
fn count(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

/// A row of a list. No line between rows, as in Video: the spacing groups them.
fn list_row() -> gpui::Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(16.))
        .py(px(10.))
}

/// A backup's date from its name, `memcard-20261127-132426.ps2` (the Mac's time when it was
/// made), in the short format of [`short_date`]; `None` for a name in another shape.
fn backup_date(name: &str) -> Option<String> {
    let stamp = name.strip_prefix("memcard-")?;
    let number = |range: std::ops::Range<usize>| stamp.get(range)?.parse::<u32>().ok();
    if stamp.as_bytes().get(8) != Some(&b'-') {
        return None;
    }
    let (year, month, day) = (number(0..4)?, number(4..6)?, number(6..8)?);
    let (hour, minute) = (number(9..11)?, number(11..13)?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 {
        return None;
    }
    Some(tr!(
        "{day:02}/{month:02}/{year}, {hour:02}:{minute:02}",
        "{year}-{month:02}-{day:02} {hour:02}:{minute:02}"
    ))
}

/// `512 KiB` or `1,5 MiB`.
fn kib(value: u32) -> String {
    if value >= 1024 {
        {
            let text = format!("{:.1} MiB", f64::from(value) / 1024.);
            if prep::i18n::en() {
                text
            } else {
                text.replace('.', ",")
            }
        }
    } else {
        format!("{value} KiB")
    }
}

/// The save's date (ISO 8601, in Japan time) in the short pt-BR format and in the
/// Mac's time: `03/11/2026, 09:15`. If it cannot be read, shows it as it came.
fn short_date(iso: &str) -> String {
    match epoch(iso).and_then(local) {
        Some((year, month, day, hour, minute)) => {
            tr!(
                "{day:02}/{month:02}/{year}, {hour:02}:{minute:02}",
                "{year}-{month:02}-{day:02} {hour:02}:{minute:02}"
            )
        }
        None => iso.to_string(),
    }
}

/// `YYYY-MM-DDTHH:MM:SS±HH:MM` to seconds since 1970.
fn epoch(iso: &str) -> Option<i64> {
    let number = |range: std::ops::Range<usize>| iso.get(range)?.parse::<i64>().ok();
    let bytes = iso.as_bytes();
    if bytes.len() != 25 || bytes[10] != b'T' {
        return None;
    }
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    let (hour, minute, second) = (number(11..13)?, number(14..16)?, number(17..19)?);
    let offset = (number(20..22)? * 60 + number(23..25)?) * 60;
    let offset = match bytes[19] {
        b'+' => offset,
        b'-' => -offset,
        _ => return None,
    };
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    // Days since 1970-01-01 (Howard Hinnant's `days_from_civil`).
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + hour * 3600 + minute * 60 + second - offset)
}

/// macOS's `struct tm`.
#[repr(C)]
struct Tm {
    sec: std::ffi::c_int,
    min: std::ffi::c_int,
    hour: std::ffi::c_int,
    mday: std::ffi::c_int,
    mon: std::ffi::c_int,
    year: std::ffi::c_int,
    wday: std::ffi::c_int,
    yday: std::ffi::c_int,
    isdst: std::ffi::c_int,
    gmtoff: std::ffi::c_long,
    zone: *const std::ffi::c_char,
}

unsafe extern "C" {
    fn localtime_r(time: *const i64, result: *mut Tm) -> *mut Tm;
}

/// Seconds since 1970 in the Mac's local time, with the day's daylight saving time:
/// (year, month, day, hour, minute). Through libc, to avoid adding a dependency.
fn local(epoch: i64) -> Option<(i32, i32, i32, i32, i32)> {
    let mut tm = std::mem::MaybeUninit::<Tm>::uninit();
    // SAFETY: `localtime_r` only reads `epoch` and fills `tm`; it returns null if
    // it fails, and then `tm` is not read.
    let tm = unsafe {
        if localtime_r(&epoch, tm.as_mut_ptr()).is_null() {
            return None;
        }
        tm.assume_init()
    };
    Some((tm.year + 1900, tm.mon + 1, tm.mday, tm.hour, tm.min))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn epoch_reads_the_japan_time() {
        assert_eq!(epoch("2026-11-03T21:15:30+09:00"), Some(1_793_708_130));
        assert_eq!(epoch("2000-01-01T00:00:00+09:00"), Some(946_652_400));
        assert_eq!(epoch("1970-01-01T00:00:00+00:00"), Some(0));
        assert_eq!(epoch("1970-01-01T00:00:00-03:00"), Some(10_800));
    }

    #[test]
    fn epoch_refuses_garbage() {
        assert_eq!(epoch(""), None);
        assert_eq!(epoch("2026-11-03 21:15:30+09:00"), None);
        assert_eq!(epoch("2026-13-03T21:15:30+09:00"), None);
        assert_eq!(epoch("2026-11-03T21:15:30Z"), None);
    }

    #[test]
    fn local_round_trips() {
        // 2026-11-03 12:15 UTC: in any time zone it is still November 3.
        let (year, month, day, _, _) = local(1_793_708_130).unwrap();
        assert_eq!((year, month, day), (2026, 11, 3));
        assert_eq!(short_date("sem data"), "sem data");
    }

    #[test]
    fn backup_date_reads_the_name() {
        prep::i18n::set(prep::i18n::Lang::Pt);
        assert_eq!(
            backup_date("memcard-20261127-132426.ps2").as_deref(),
            Some("27/11/2026, 13:24")
        );
        assert_eq!(
            backup_date("memcard-20261104-002710-2.ps2").as_deref(),
            Some("04/11/2026, 00:27")
        );
        assert_eq!(backup_date("memcard-sem-data.ps2"), None);
        assert_eq!(backup_date("other.ps2"), None);
    }

    #[test]
    fn kib_formats_sizes() {
        prep::i18n::set(prep::i18n::Lang::Pt);
        assert_eq!(kib(512), "512 KiB");
        assert_eq!(kib(1024), "1,0 MiB");
        assert_eq!(kib(1536), "1,5 MiB");
        assert_eq!(kib(8000), "7,8 MiB");
    }
}
