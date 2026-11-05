//! A tela Memory card (#41): os saves do card do slot 1, backup, importar e
//! exportar no formato do PCSX2, e a lista de backups com restaurar.
//!
//! O estado da tela fica em [`State`], guardado em `Launcher::card`.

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
use crate::memcard::{Backup, Save};
use crate::state::{Busy, CardState};
use crate::theme::{Palette, Tone};
use crate::ui::{self, any, card, muted, note, row, small};

/// Os seriais do GT4 que ganham o selo na lista de saves.
const GT4: [&str; 2] = ["SCUS-97328", "SCES-51719"];
fn filter() -> &'static str {
    t("Memory card do PCSX2", "PCSX2 memory card")
}

/// O estado próprio da tela.
#[derive(Default)]
pub struct State {
    /// `None` até a primeira leitura: a tela mostra "Lendo…".
    card: Option<CardState>,
    backups: Vec<Backup>,
    /// O resultado da última ação que deu certo.
    message: Option<SharedString>,
}

/// Chamado quando a aba abre.
pub fn on_enter(this: &mut Launcher, cx: &mut Context<Launcher>) {
    load(this);
    cx.notify();
}

/// Chamado quando o jogo fecha: o jogo pode ter gravado no card.
pub fn on_game_exit(this: &mut Launcher, cx: &mut Context<Launcher>) {
    load(this);
    cx.notify();
}

/// Relê o card e os backups.
fn load(this: &mut Launcher) {
    this.card.card = Some(this.backend.card_status());
    this.card.backups = this.backend.card_backups();
}

/// Mostra o resultado de uma ação: a mensagem no cartão ou o erro na faixa
/// vermelha. Depois relê o card.
fn finish(this: &mut Launcher, result: Result<String, String>, cx: &mut Context<Launcher>) {
    this.card.message = None;
    let result = result.map(|message| this.card.message = Some(message.into()));
    load(this);
    this.attempt(result, cx);
}

fn backup(this: &mut Launcher, cx: &mut Context<Launcher>) {
    let result = this
        .backend
        .card_backup()
        .map(|path| tr!("Backup salvo: {}", "Backup saved: {}", path.display()));
    finish(this, result, cx);
}

fn import(this: &mut Launcher, path: PathBuf, cx: &mut Context<Launcher>) {
    let result = this.backend.card_import(&path).map(|saved| match saved {
        Some(saved) => tr!(
            "Card importado. O anterior ficou em {}.",
            "Card imported. The previous one is in {}.",
            saved.display()
        ),
        None => t("Card importado.", "Card imported.").into(),
    });
    finish(this, result, cx);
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
        // Sem card não há o que perder; com card, pergunta antes de trocar.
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

/// Pergunta com os botões `ok` e Cancelar; `true` se escolheu `ok`.
async fn confirm(title: &str, question: String, ok: &str) -> bool {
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
            let result = this.backend.card_export(&path).map(|()| {
                tr!(
                    "Card exportado para {}.",
                    "Card exported to {}.",
                    path.display()
                )
            });
            finish(this, result, cx);
        });
    })
    .detach();
}

/// Pergunta antes de trocar o card pelo backup.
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
            let result = this
                .backend
                .card_import(&path)
                .map(|_| tr!("{name} restaurado.", "{name} restored."));
            finish(this, result, cx);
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
                .disabled(!exists)
                .on_click(cx.listener(|this, _, _, cx| backup(this, cx))),
        )
        .child(
            ui::button("card-import", t("Importar do PCSX2…", "Import from PCSX2…"))
                .disabled(playing)
                .on_click(cx.listener(|_, _, _, cx| choose_import(cx))),
        )
        .child(
            ui::button("card-export", t("Exportar…", "Export…"))
                .disabled(!exists)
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
            "O formato é o do PCSX2 (.ps2 de 8 MiB com ECC). Importar ou restaurar faz um \
         backup do card atual antes.",
            "The format is PCSX2's (8 MiB .ps2 with ECC). Importing or restoring backs up \
         the current card first.",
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
                        .disabled(playing)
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

/// O que há no card: um aviso ou a tabela de saves.
fn content(state: Option<&CardState>, p: &Palette) -> AnyElement {
    let Some(state) = state else {
        return any(muted(p, t("Lendo…", "Reading…")));
    };
    if !state.exists {
        return any(note(
            p,
            Tone::Info,
            t(
                "Ainda não há memory card. O jogo cria um quando você salvar, ou importe um do PCSX2.",
                "There is no memory card yet. The game creates one when you save, or import one from PCSX2.",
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

/// A data do save (ISO 8601, na hora do Japão) no formato curto pt-BR e na
/// hora do Mac: `03/11/2026, 09:15`. Se não der para ler, mostra como veio.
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

/// `AAAA-MM-DDTHH:MM:SS±HH:MM` em segundos desde 1970.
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
    // Dias desde 1970-01-01 (o `days_from_civil` de Howard Hinnant).
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + hour * 3600 + minute * 60 + second - offset)
}

/// O `struct tm` do macOS.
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

/// Segundos desde 1970 na hora local do Mac, com o horário de verão do dia:
/// (ano, mês, dia, hora, minuto). Pela libc, para não trazer dependência.
fn local(epoch: i64) -> Option<(i32, i32, i32, i32, i32)> {
    let mut tm = std::mem::MaybeUninit::<Tm>::uninit();
    // SAFETY: `localtime_r` só lê `epoch` e preenche `tm`; devolve nulo se
    // falhar, e aí `tm` não é lido.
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
        // 2026-11-03 12:15 UTC: em qualquer fuso ainda é 3 de novembro.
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
