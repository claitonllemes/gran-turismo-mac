//! The GT4 save editor's panel on the Memory card screen (#227): the credits, the game day and the
//! license tests' medals of the GT4 save on the card. Changes wait in the panel until Save to
//! Card writes them (the card becomes a backup first); the game must be closed.

use gpui::{
    AnyElement, AppContext, Context, ParentElement, SharedString, Styled, Window, div, img,
    prelude::FluentBuilder, px,
};
use gpui_component::Disableable;
use gpui_component::button::Button;
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::menu::{DropdownMenu, PopupMenu, PopupMenuItem};

use prep::i18n::t;
use prep::tr;

use super::super::settings::{fold, option_row};
use super::{State, run};
use crate::app::Launcher;
use crate::art::{Icon, Shade};
use crate::memcard::SaveDir;
use crate::memcard::gt4::{
    Gt4Save, License, LicenseTest, MAX_CREDITS, Medal, NAME_LETTERS, clock_date, valid_name,
};
use crate::theme::{Palette, Tone};
use crate::ui::{self, any, muted, note};

/// The GT4 save as read from the card, and the editor's copy with the changes not yet written.
pub struct Editor {
    pub dir: SaveDir,
    pub save: Gt4Save,
}

/// The credits the menu offers.
const CREDITS: [u64; 5] = [1_000_000, 10_000_000, 50_000_000, 100_000_000, MAX_CREDITS];
/// The days the menu moves the game by.
const DAYS: [i64; 6] = [7, 30, 100, 365, -7, -30];
/// The hidden codes need a year of game days (#168).
const CODES_DAY: u32 = 365;

/// After a read: keeps the editor's changes while the card holds the same save, else takes the
/// save as read.
pub fn update(state: &mut State, read: Result<Option<(SaveDir, Gt4Save)>, String>) {
    state.gt4 = match read {
        Ok(None) => None,
        Err(error) => Some(Err(error)),
        Ok(Some((dir, save))) => match state.gt4.take() {
            Some(Ok(editor)) if editor.save.changed() && editor.dir == dir => Some(Ok(editor)),
            _ => Some(Ok(Editor { dir, save })),
        },
    };
}

/// Makes the name field once, and puts the save's name in it when the save's name changed by
/// anything but typing (a read, Discard).
pub fn name_field(this: &mut Launcher, window: &mut Window, cx: &mut Context<Launcher>) {
    let Some(Ok(editor)) = &this.card.gt4 else {
        return;
    };
    let name = editor.save.name();
    let input = match &this.card.name_input {
        Some(input) => input.clone(),
        None => {
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(t("Nome", "Name"))
                    .validate(|text, _| valid_name(text))
            });
            let subscription = cx.subscribe_in(
                &input,
                window,
                |this: &mut Launcher, input, event: &InputEvent, _, cx| {
                    if !matches!(event, InputEvent::Change) {
                        return;
                    }
                    let typed = input.read(cx).value().to_string();
                    if let Some(Ok(editor)) = &mut this.card.gt4
                        && editor.save.name() != typed
                        && editor.save.set_name(&typed)
                    {
                        this.card.name_shown = typed;
                        this.card.message = None;
                        cx.notify();
                    }
                },
            );
            this.card.name_input = Some(input.clone());
            this.card.name_subscription = Some(subscription);
            this.card.name_shown = String::new();
            input
        }
    };
    if this.card.name_shown != name {
        this.card.name_shown = name.clone();
        input.update(cx, |state, cx| state.set_value(name, window, cx));
    }
}

fn edit(this: &mut Launcher, cx: &mut Context<Launcher>, change: impl FnOnce(&mut Gt4Save)) {
    if let Some(Ok(editor)) = &mut this.card.gt4 {
        change(&mut editor.save);
        this.card.message = None;
        cx.notify();
    }
}

fn set_medals(
    this: &mut Launcher,
    cx: &mut Context<Launcher>,
    tests: Vec<LicenseTest>,
    medal: Medal,
) {
    let today = clock_date();
    edit(this, cx, |save| {
        for test in &tests {
            save.set_medal(test, medal, today);
        }
    });
}

fn write(this: &mut Launcher, cx: &mut Context<Launcher>) {
    if this.backend.busy == crate::state::Busy::Playing {
        this.attempt(
            Err(t(
                "feche o jogo antes de gravar o save: ele grava o card enquanto roda",
                "close the game before saving: it writes the card while it runs",
            )
            .into()),
            cx,
        );
        return;
    }
    let Some(Ok(editor)) = &this.card.gt4 else {
        return;
    };
    let (dir, save) = (editor.dir.clone(), editor.save.clone());
    run(this, cx, move |files| {
        Some(files.write_gt4(&dir, &save).map(|saved| match saved {
            Some(saved) => tr!(
                "Save do GT4 gravado. O card anterior ficou em {}.",
                "GT4 save written. The previous card is in {}.",
                saved.display()
            ),
            None => t("Nada mudou no save.", "Nothing changed in the save.").into(),
        }))
    });
}

fn discard(this: &mut Launcher, cx: &mut Context<Launcher>) {
    if let Some(Ok(editor)) = &mut this.card.gt4 {
        editor.save = Gt4Save::read(&editor.dir).unwrap_or_else(|_| editor.save.clone());
    }
    run(this, cx, |_| None);
}

/// `71.845 Cr` / `71,845 Cr`.
fn credits(value: u64) -> String {
    let digits = value.to_string();
    let mark = if prep::i18n::en() { ',' } else { '.' };
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(mark);
        }
        out.push(c);
    }
    format!("{out} Cr")
}

/// The game's date and how many days have gone by.
fn day(save: &Gt4Save) -> String {
    let (year, month, day) = save.date();
    let days = save.days();
    tr!(
        "{day:02}/{month:02}/{year} · dia {days}",
        "{year}-{month:02}-{day:02} · day {days}"
    )
}

fn license_name(category: &str) -> &'static str {
    match category {
        "l0b" => t("Licença B", "B License"),
        "l0a" => t("Licença A", "A License"),
        "lib" => t("Licença Internacional B", "International B License"),
        "lia" => t("Licença Internacional A", "International A License"),
        "l0s" => t("Super Licença", "Super License"),
        _ => t("Coffee Breaks", "Coffee Breaks"),
    }
}

/// `B-1`, `IA-12`, `Coffee Break 3`.
fn test_name(test: &LicenseTest) -> String {
    let n: u32 = test.label[3..].parse().unwrap_or(0);
    match &test.label[..3] {
        "l0b" => format!("B-{n}"),
        "l0a" => format!("A-{n}"),
        "lib" => format!("IB-{n}"),
        "lia" => format!("IA-{n}"),
        "l0s" => format!("S-{n}"),
        _ => format!("Coffee Break {n}"),
    }
}

fn medal_name(medal: Medal) -> &'static str {
    match medal {
        Medal::Gold => t("Ouro", "Gold"),
        Medal::Silver => t("Prata", "Silver"),
        Medal::Bronze => t("Bronze", "Bronze"),
        Medal::Passed => t("Passou", "Passed"),
        Medal::None => t("Sem medalha", "No medal"),
    }
}

/// `1:02.345`.
fn time(ms: u32) -> String {
    let (minutes, seconds, ms) = (ms / 60_000, ms / 1000 % 60, ms % 1000);
    format!("{minutes}:{seconds:02}.{ms:03}")
}

/// How many tests have each medal: `16 ouro`, `10 ouro · 6 sem medalha`.
fn summary<'a>(save: &Gt4Save, tests: impl Iterator<Item = &'a LicenseTest>) -> String {
    let mut counts = [0usize; 5];
    for test in tests {
        counts[save.medal(test) as usize] += 1;
    }
    [
        Medal::Gold,
        Medal::Silver,
        Medal::Bronze,
        Medal::Passed,
        Medal::None,
    ]
    .into_iter()
    .filter(|&m| counts[m as usize] > 0)
    .map(|m| format!("{} {}", counts[m as usize], medal_name(m).to_lowercase()))
    .collect::<Vec<_>>()
    .join(" · ")
}

/// A button that opens a menu, like the automatic backups' limit.
fn menu_button(
    id: &'static str,
    label: String,
    disabled: bool,
    menu: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
) -> AnyElement {
    any(Button::new(id)
        .accessibility_label(label.clone())
        .rounded(px(9.))
        .h(px(34.))
        .pl(px(14.))
        .pr(px(10.))
        .min_w(px(150.))
        .disabled(disabled)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(10.))
                .w_full()
                .child(div().text_size(px(14.)).child(label))
                .child(img(crate::art::icon(Icon::Open, Shade::Muted)).size(px(15.))),
        )
        .dropdown_menu(menu))
}

/// A menu item with a check mark slot.
fn choice(
    label: impl Into<SharedString>,
    checked: bool,
    launcher: gpui::Entity<Launcher>,
    action: impl Fn(&mut Launcher, &mut Context<Launcher>) + 'static,
) -> PopupMenuItem {
    let label = label.into();
    PopupMenuItem::element(move |_, _| {
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.))
            .w_full()
            .child(div().flex_none().size(px(15.)).when(checked, |slot| {
                slot.child(img(crate::art::icon(Icon::Check, Shade::Ink)).size(px(15.)))
            }))
            .child(div().flex_1().child(label.clone()))
    })
    .on_click(move |_, _, cx| launcher.update(cx, |this, cx| action(this, cx)))
}

/// Gold, silver, bronze and none for `tests`, the current one checked when they all have it.
fn medal_items(
    menu: PopupMenu,
    tests: &[LicenseTest],
    current: Option<Medal>,
    launcher: &gpui::Entity<Launcher>,
) -> PopupMenu {
    let mut menu = menu;
    for medal in [Medal::Gold, Medal::Silver, Medal::Bronze, Medal::None] {
        let tests = tests.to_vec();
        menu = menu.item(choice(
            medal_name(medal),
            current == Some(medal),
            launcher.clone(),
            move |this, cx| set_medals(this, cx, tests.clone(), medal),
        ));
    }
    menu
}

/// The panel, when the card holds a GT4 save (or one that cannot be read).
pub fn panel(
    state: &State,
    playing: bool,
    p: &Palette,
    cx: &mut Context<Launcher>,
) -> Option<AnyElement> {
    let editor = state.gt4.as_ref()?;
    let locked = playing || state.working > 0;
    let launcher = cx.entity();
    let mut rows: Vec<AnyElement> = Vec::new();
    let summary_line;
    match editor {
        Err(error) => {
            summary_line = t("Não pode ser editado", "Cannot be edited").to_string();
            rows.push(any(note(
                p,
                Tone::Error,
                tr!(
                    "O save não pode ser editado: {}.",
                    "The save cannot be edited: {}.",
                    error
                ),
            )
            .my(px(8.))));
        }
        Ok(Editor { save, .. }) => {
            summary_line = format!("{} · {}", save.name(), credits(save.credits()));
            if playing {
                rows.push(any(note(
                    p,
                    Tone::Info,
                    t(
                        "O jogo está aberto: feche-o para editar o save.",
                        "The game is open: close it to edit the save.",
                    ),
                )
                .my(px(8.))));
            }
            if let Some(input) = &state.name_input {
                rows.push(option_row(
                    p,
                    "gt4-name",
                    t("Nome", "Name"),
                    tr!(
                        "Até {NAME_LETTERS} letras ou números, sem espaço",
                        "Up to {NAME_LETTERS} letters or digits, no spaces"
                    ),
                    t(
                        "O nome do jogador, como na tela de nome do jogo (a Home mostra \"Ariel's \
                         Home\"). Um campo vazio mantém o nome atual.",
                        "The player's name, as on the game's name page (Home shows \"Ariel's \
                         Home\"). An empty field keeps the current name.",
                    ),
                    any(div().w(px(170.)).child(Input::new(input).disabled(locked))),
                ));
            }
            let current = save.credits();
            let menu_launcher = launcher.clone();
            rows.push(option_row(
                p,
                "gt4-credits",
                t("Créditos", "Credits"),
                t("Até 999.999.999", "Up to 999,999,999"),
                t(
                    "Os créditos ficam no cabeçalho do arquivo garage do save. O jogo mostra até \
                     nove dígitos.",
                    "The credits are kept in the header of the save's garage file. The game shows \
                     up to nine digits.",
                ),
                menu_button(
                    "gt4-credits",
                    credits(current),
                    locked,
                    move |menu, _, _| {
                        let mut menu = menu.min_w(px(170.));
                        for value in CREDITS {
                            menu = menu.item(choice(
                                credits(value),
                                value == current,
                                menu_launcher.clone(),
                                move |this, cx| edit(this, cx, |save| save.set_credits(value)),
                            ));
                        }
                        menu
                    },
                ),
            ));
            let days = save.days();
            let menu_launcher = launcher.clone();
            rows.push(option_row(
                p,
                "gt4-day",
                t("Dia do jogo", "Game day"),
                day(save),
                t(
                    "Avançar põe dias vazios no diário do jogo; voltar tira os dias mais \
                     recentes do diário. Os códigos ocultos do GT4 pedem 365 dias.",
                    "Going on puts empty days in the game's diary; going back takes the latest \
                     days out of it. GT4's hidden codes need 365 days.",
                ),
                menu_button(
                    "gt4-day",
                    tr!("Dia {}", "Day {}", days),
                    locked,
                    move |menu, _, _| {
                        let mut menu = menu.min_w(px(190.));
                        if days < CODES_DAY {
                            menu = menu
                                .item(choice(
                                    t("Dia 365 (libera os códigos)", "Day 365 (opens the codes)"),
                                    false,
                                    menu_launcher.clone(),
                                    |this, cx| edit(this, cx, |save| save.set_days(CODES_DAY)),
                                ))
                                .separator();
                        }
                        for step in DAYS {
                            if step < 0 && days < step.unsigned_abs() as u32 {
                                continue;
                            }
                            let label = if step > 0 {
                                tr!("Avançar {} dias", "Forward {} days", step)
                            } else {
                                tr!("Voltar {} dias", "Back {} days", -step)
                            };
                            if step == -7 {
                                menu = menu.separator();
                            }
                            menu = menu.item(choice(
                                label,
                                false,
                                menu_launcher.clone(),
                                move |this, cx| {
                                    edit(this, cx, |save| {
                                        save.set_days((save.days() as i64 + step).max(0) as u32)
                                    })
                                },
                            ));
                        }
                        menu
                    },
                ),
            ));
            licenses(state, save, locked, p, &launcher, &mut rows);
            let changed = save.changed();
            rows.push(any(div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.))
                .py(px(12.))
                .child(
                    muted(
                        p,
                        if changed {
                            t(
                                "Alterações ainda não gravadas no card.",
                                "Changes not yet written to the card.",
                            )
                        } else {
                            t("Sem alterações.", "No changes.")
                        },
                    )
                    .flex_1()
                    .text_size(px(13.)),
                )
                .child(
                    ui::button("gt4-discard", t("Descartar", "Discard"))
                        .disabled(!changed || state.working > 0)
                        .on_click(cx.listener(|this, _, _, cx| discard(this, cx))),
                )
                .child(
                    ui::button("gt4-save", t("Gravar no card", "Save to Card"))
                        .disabled(!changed || locked)
                        .on_click(cx.listener(|this, _, _, cx| write(this, cx))),
                )));
        }
    }
    Some(fold(
        p,
        "card-gt4",
        Icon::Game,
        t("Save do GT4", "GT4 save"),
        summary_line,
        &state.gt4_panel,
        super::panels,
        1,
        rows,
        cx,
    ))
}

/// A row for every license, and one for all of them; each opens the medal for all its tests or,
/// in a submenu, for one test.
fn licenses(
    state: &State,
    save: &Gt4Save,
    locked: bool,
    p: &Palette,
    launcher: &gpui::Entity<Launcher>,
    rows: &mut Vec<AnyElement>,
) {
    let list = match &state.licenses {
        None => {
            rows.push(any(muted(
                p,
                t(
                    "Lendo as licenças do disco.",
                    "Reading the licenses from the disc.",
                ),
            )
            .py(px(10.))));
            return;
        }
        Some(Err(error)) => {
            rows.push(any(note(
                p,
                Tone::Info,
                tr!(
                    "As medalhas pedem o disco do jogo: {}.",
                    "The medals need the game's disc: {}.",
                    error
                ),
            )
            .my(px(8.))));
            return;
        }
        Some(Ok(list)) => list,
    };
    let all: Vec<LicenseTest> = list.iter().flat_map(|l| l.tests.clone()).collect();
    let all_medal = common(save, &all);
    let menu_launcher = launcher.clone();
    rows.push(option_row(
        p,
        "gt4-licenses",
        t("Todas as licenças", "All licenses"),
        summary(save, all.iter()),
        t(
            "Cada teste recebe a medalha no registro do jogo e o tempo limite dela no ranking \
             do teste, datado de hoje. Um tempo melhor que a medalha sai do ranking; Sem medalha \
             limpa o teste.",
            "Each test gets the medal in the game's record and the medal's time limit in the \
             test's ranking, dated today. A time better than the medal leaves the ranking; No \
             medal clears the test.",
        ),
        menu_button(
            "gt4-licenses",
            all_medal
                .map_or(t("Escolher", "Choose"), medal_name)
                .to_string(),
            locked,
            move |menu, _, _| medal_items(menu.min_w(px(170.)), &all, all_medal, &menu_launcher),
        ),
    ));
    for license in list {
        rows.push(license_row(save, license, locked, p, launcher));
    }
}

/// The medal every test of `tests` has, if they all have the same.
fn common(save: &Gt4Save, tests: &[LicenseTest]) -> Option<Medal> {
    let first = save.medal(tests.first()?);
    tests
        .iter()
        .all(|t| save.medal(t) == first)
        .then_some(first)
}

fn license_row(
    save: &Gt4Save,
    license: &License,
    locked: bool,
    p: &Palette,
    launcher: &gpui::Entity<Launcher>,
) -> AnyElement {
    let id: &'static str = match license.category {
        "l0b" => "gt4-l0b",
        "l0a" => "gt4-l0a",
        "lib" => "gt4-lib",
        "lia" => "gt4-lia",
        "l0s" => "gt4-l0s",
        _ => "gt4-l0c",
    };
    let tests = license.tests.clone();
    let current = common(save, &tests);
    // What each test has now, for its submenu's label.
    let states: Vec<(Medal, Option<u32>)> = tests
        .iter()
        .map(|t| (save.medal(t), save.best_time(t)))
        .collect();
    let menu_launcher = launcher.clone();
    option_row(
        p,
        id,
        license_name(license.category),
        summary(save, tests.iter()),
        t(
            "O menu dá a mesma medalha a todos os testes da licença, ou a um teste só no \
             submenu dele.",
            "The menu gives every test of the license the same medal, or one test its own in \
             its submenu.",
        ),
        menu_button(
            id,
            current.map_or(t("Misto", "Mixed"), medal_name).to_string(),
            locked,
            move |menu, window, cx| {
                let mut menu =
                    medal_items(menu.min_w(px(190.)), &tests, current, &menu_launcher).separator();
                for (test, (medal, best)) in tests.iter().zip(&states) {
                    let label = match best {
                        Some(ms) => format!(
                            "{} · {} · {}",
                            test_name(test),
                            medal_name(*medal),
                            time(*ms)
                        ),
                        None => format!("{} · {}", test_name(test), medal_name(*medal)),
                    };
                    let (one, medal, launcher) =
                        (vec![test.clone()], *medal, menu_launcher.clone());
                    menu = menu.submenu(label, window, cx, move |menu, _, _| {
                        medal_items(menu, &one, Some(medal), &launcher)
                    });
                }
                menu
            },
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credits_and_times_read_as_the_game_shows_them() {
        assert_eq!(time(62_345), "1:02.345");
        assert_eq!(time(10_148), "0:10.148");
        let text = credits(71_845);
        assert!(text == "71.845 Cr" || text == "71,845 Cr");
        assert!(credits(999).starts_with("999 "));
    }
}
