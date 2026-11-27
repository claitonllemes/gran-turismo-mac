//! The Memory card screen (#41): the saves on the slot 1 card, backup, import and
//! export in PCSX2's format, import of a single GT4 save from a save tool's file
//! (#179), and the list of backups with restore.
//!
//! The screen's state is in [`State`], kept in `Launcher::card`.

use std::path::PathBuf;

use gpui::{
    AnyElement, Context, ElementId, FontWeight, ParentElement, SharedString, Styled, Window, div,
    px, white,
};
use gpui_component::Disableable;
use rfd::{AsyncFileDialog, AsyncMessageDialog, MessageButtons, MessageDialogResult, MessageLevel};

use prep::i18n::t;
use prep::tr;

use crate::app::Launcher;
use crate::memcard::{Backup, Save, SaveDir, savefile};
use crate::state::{Busy, CardFiles, CardState};
use crate::theme::{Palette, Tone};
use crate::ui::{self, any, card, muted, note, row, small};

/// The GT4 serials that get the badge in the saves list.
const GT4: [&str; 2] = ["SCUS-97328", "SCES-51719"];
fn filter() -> &'static str {
    t("Memory card do PCSX2", "PCSX2 memory card")
}

/// The screen's own state.
#[derive(Default)]
pub struct State {
    /// `None` until the first read: the screen shows a reading message. Later reads keep
    /// the last one on screen until they finish.
    card: Option<CardState>,
    backups: Vec<Backup>,
    /// The result of the last action that succeeded.
    message: Option<SharedString>,
    /// Reads, backups, imports and exports running: the buttons wait for them.
    working: u32,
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
    let task = cx.background_executor().spawn(async move {
        let result = job(&files);
        (result, files.status(), files.backups())
    });
    cx.spawn(async move |this, cx| {
        let (result, card, backups) = task.await;
        let _ = this.update(cx, |this, cx| {
            this.card.working -= 1;
            this.card.card = Some(card);
            this.card.backups = backups;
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
        Some(
            files
                .backup()
                .map(|path| tr!("Backup salvo: {}", "Backup saved: {}", path.display())),
        )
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
        Some(files.import(&path).map(|saved| match saved {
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
    let (name, path) = (backup.name.clone(), backup.path.clone());
    cx.spawn(async move |this, cx| {
        let question = tr!(
            "Trocar o memory card atual por {name}? O atual vira um backup antes.",
            "Replace the current memory card with {name}? The current one is backed up first."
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
                        .import(&path)
                        .map(|_| tr!("{name} restaurado.", "{name} restored.")),
                )
            });
        });
    })
    .detach();
}

pub fn render(
    this: &mut Launcher,
    p: &Palette,
    _window: &mut Window,
    cx: &mut Context<Launcher>,
) -> Vec<AnyElement> {
    let playing = this.backend.busy == Busy::Playing;
    let state = &this.card;
    let working = state.working > 0;
    let exists = state.card.as_ref().is_some_and(|c| c.exists);

    let mut items: Vec<AnyElement> = Vec::new();
    if let Some(message) = &state.message {
        items.push(any(note(p, Tone::Ok, message.clone())));
    }
    items.push(content(state.card.as_ref(), p));
    if let Some(c) = state.card.as_ref().and_then(|c| c.card.as_ref())
        && c.formatted
    {
        items.push(any(small(
            p,
            tr!("{} livres de 8 MiB.", "{} free of 8 MiB.", kib(c.free_kib)),
        )));
    }
    if let Some(c) = &state.card {
        items.push(any(small(p, c.path.display().to_string())));
    }
    items.push(any(row()
        .child(
            ui::button("card-backup", t("Fazer backup", "Back Up"))
                .disabled(!exists || working)
                .on_click(cx.listener(|this, _, _, cx| backup(this, cx))),
        )
        .child(
            ui::button("card-save", t("Importar save do GT4…", "Import GT4 Save…"))
                .disabled(playing || working)
                .on_click(cx.listener(|_, _, _, cx| choose_save(cx))),
        )
        .child(
            ui::button(
                "card-import",
                t("Trocar o card (.ps2)…", "Replace Card (.ps2)…"),
            )
            .disabled(playing || working)
            .on_click(cx.listener(|_, _, _, cx| choose_import(cx))),
        )
        .child(
            ui::button("card-export", t("Exportar…", "Export…"))
                .disabled(!exists || working)
                .on_click(cx.listener(|_, _, _, cx| choose_export(cx))),
        )));
    if playing {
        items.push(any(note(
            p,
            Tone::Info,
            t(
                "Feche o jogo para importar ou restaurar um card.",
                "Close the game to import or restore a card.",
            ),
        )));
    }
    items.push(any(small(
        p,
        t(
            "Importar save grava um save do GT4 americano (.psu, .max, .cbs, .xps, .sps ou \
         de outro card .ps2) neste card. Trocar o card usa um card inteiro do PCSX2 (.ps2 de \
         8 MiB com ECC). Os dois fazem um backup do card atual antes.",
            "Import Save writes a US GT4 save (.psu, .max, .cbs, .xps, .sps or from another \
         .ps2 card) into this card. Replace Card uses a whole PCSX2 card (8 MiB .ps2 with \
         ECC). Both back up the current card first.",
        ),
    )
    .mt(px(10.))));

    let backups = if state.backups.is_empty() {
        vec![any(muted(p, t("Nenhum backup ainda.", "No backups yet.")))]
    } else {
        state
            .backups
            .iter()
            .enumerate()
            .map(|(ix, backup)| {
                let restore = backup.clone();
                let saves = if backup.saves == 1 { "save" } else { "saves" };
                any(table_row(p, ix > 0)
                    .child(div().flex_1().min_w_0().child(backup.name.clone()))
                    .child(
                        div()
                            .w(px(90.))
                            .text_color(p.muted)
                            .child(format!("{} {saves}", backup.saves)),
                    )
                    .child(
                        ui::button(
                            ElementId::Name(format!("restore-{}", backup.name).into()),
                            t("Restaurar", "Restore"),
                        )
                        .disabled(playing || working)
                        .on_click(cx.listener(move |_, _, _, cx| confirm_restore(&restore, cx))),
                    ))
            })
            .collect()
    };

    vec![
        any(card(p, "Memory card (slot 1)", items)),
        any(card(p, t("Backups", "Backups"), backups)),
    ]
}

/// What is on the card: a notice or the table of saves.
fn content(state: Option<&CardState>, p: &Palette) -> AnyElement {
    let Some(state) = state else {
        return any(muted(p, t("Lendo…", "Reading…")));
    };
    if !state.exists {
        return any(note(
            p,
            Tone::Info,
            t(
                "Ainda não há memory card. O jogo cria um quando você salvar; importar um save ou trocar o card também cria.",
                "There is no memory card yet. The game creates one when you save; importing a save or replacing the card also creates one.",
            ),
        ));
    }
    if let Some(error) = &state.error {
        return any(note(p, Tone::Error, error.clone()));
    }
    let Some(card) = state.card.as_ref().filter(|card| card.formatted) else {
        return any(note(
            p,
            Tone::Warn,
            t(
                "O card não está formatado. O GT4 oferece formatar quando você salvar.",
                "The card is not formatted. GT4 offers to format it when you save.",
            ),
        ));
    };
    if card.saves.is_empty() {
        return any(note(
            p,
            Tone::Info,
            t(
                "O card está formatado e vazio.",
                "The card is formatted and empty.",
            ),
        ));
    }
    let header = table_row(p, false)
        .text_size(px(12.))
        .text_color(p.muted)
        .child(div().flex_1().child("Save"))
        .child(div().w(px(140.)).child(t("Gravado em", "Saved on")))
        .child(div().w(px(80.)).child(t("Tamanho", "Size")));
    let rows = card.saves.iter().map(|save| any(save_row(save, p)));
    any(div().flex().flex_col().child(header).children(rows))
}

fn save_row(save: &Save, p: &Palette) -> gpui::Div {
    let gt4 = GT4.iter().any(|serial| save.name.contains(serial));
    let mut name = div()
        .flex()
        .flex_row()
        .items_center()
        .flex_1()
        .min_w_0()
        .child(save.name.clone());
    if gt4 {
        name = name.child(
            div()
                .ml(px(8.))
                .px(px(5.))
                .py(px(1.))
                .rounded(px(4.))
                .bg(p.accent)
                .text_color(white())
                .text_size(px(10.))
                .font_weight(FontWeight::BOLD)
                .child("GT4"),
        );
    }
    table_row(p, true)
        .child(name)
        .child(div().w(px(140.)).child(short_date(&save.modified)))
        .child(div().w(px(80.)).child(kib(save.kib)))
}

/// A table row, with a rule above it.
fn table_row(p: &Palette, line: bool) -> gpui::Div {
    let row = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(12.))
        .px(px(6.))
        .py(px(4.));
    if line {
        row.border_t_1().border_color(p.line)
    } else {
        row
    }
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
    fn kib_formats_sizes() {
        prep::i18n::set(prep::i18n::Lang::Pt);
        assert_eq!(kib(512), "512 KiB");
        assert_eq!(kib(1024), "1,0 MiB");
        assert_eq!(kib(1536), "1,5 MiB");
        assert_eq!(kib(8000), "7,8 MiB");
    }
}
