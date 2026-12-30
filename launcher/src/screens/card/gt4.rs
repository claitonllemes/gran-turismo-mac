//! The GT4 save editor's panel on the Memory card screen (#227): the credits, the game day, the
//! license tests' medals, the missions and events to complete (#380, #410) and the prize cars
//! missing from the garage (#248, #249), of the GT4 save on the card. Changes wait in the panel until Save to
//! Card writes them (the card becomes a backup first); the game must be closed.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, AppContext, Context, Entity, ParentElement, SharedString, Styled, Subscription,
    Window, div, img, prelude::FluentBuilder, px,
};
use gpui_component::button::Button;
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::menu::{DropdownMenu, PopupMenu, PopupMenuItem};
use gpui_component::{Disableable, FocusableExt};

use prep::i18n::t;
use prep::tr;

use super::super::settings::{fold, option_row};
use super::{State, run};
use crate::app::Launcher;
use crate::art::{Icon, Shade};
use crate::memcard::SaveDir;
use crate::memcard::gt4::disc::MISSION_SETS;
use crate::memcard::gt4::halls::{HALLS, Hall, HallEvent, MAKERS};
use crate::memcard::gt4::{
    Disc, Event, Gt4Save, License, LicenseTest, Medal, NAME_LETTERS, clock_date, valid_name,
};
use crate::settings::NEW_PROGRESS_EDITOR;
use crate::theme::{Palette, Tone};
use crate::ui::{self, any, muted, note};

/// The GT4 save as read from the card, and the editor's copy with the changes not yet written.
pub struct Editor {
    pub dir: SaveDir,
    pub save: Gt4Save,
}

/// The credits the menu offers.
const CREDITS: [u64; 4] = [1_000_000, 10_000_000, 50_000_000, 100_000_000];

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

/// A text field of the panel, made at the first render with a window, and the value last put in
/// it from the save (typing does not put it back).
pub struct Field {
    input: Entity<InputState>,
    _subscription: Subscription,
    _focus: Subscription,
    /// Whether the field has the keyboard, for its border (`element` has no window to ask).
    focused: Rc<Cell<bool>>,
    shown: String,
}

impl Field {
    fn new(
        placeholder: &'static str,
        valid: fn(&str) -> bool,
        on_event: fn(
            &mut Launcher,
            &Entity<InputState>,
            &InputEvent,
            &mut Window,
            &mut Context<Launcher>,
        ),
        window: &mut Window,
        cx: &mut Context<Launcher>,
    ) -> Field {
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(placeholder)
                .validate(move |text, _| valid(text))
        });
        let subscription = cx.subscribe_in(&input, window, on_event);
        let focused = Rc::new(Cell::new(false));
        let flag = focused.clone();
        let focus = cx.subscribe_in(&input, window, move |_, _, event, _, cx| {
            let on = match event {
                InputEvent::Focus => true,
                InputEvent::Blur => false,
                _ => return,
            };
            flag.set(on);
            cx.notify();
        });
        Field {
            input,
            _subscription: subscription,
            _focus: focus,
            focused,
            shown: String::new(),
        }
    }

    /// Puts `value` in the field when the save's value changed by anything but typing.
    fn show(&mut self, value: String, window: &mut Window, cx: &mut Context<Launcher>) {
        if self.shown != value {
            self.shown = value.clone();
            self.input
                .update(cx, |state, cx| state.set_value(value, window, cx));
        }
    }

    /// The field drawn like the menu buttons (`menu_button`). No focus ring: the field with the
    /// keyboard only gets a slightly darker 1 px border.
    fn element(&self, locked: bool, p: &Palette) -> AnyElement {
        let input = Input::new(&self.input).disabled(locked).focus_ring(false);
        any(div().w(px(150.)).child(
            Styled::h(input, px(34.))
                .when(self.focused.get(), |this| {
                    this.border_color(p.muted.opacity(0.5))
                })
                .bg(p.panel)
                .rounded(px(9.))
                .pl(px(14.))
                .pr(px(10.))
                .text_size(px(14.)),
        ))
    }
}

/// A game day as typed: up to four digits (the editor keeps at most 9,999 days).
fn valid_day(text: &str) -> bool {
    text.len() <= 4 && text.bytes().all(|b| b.is_ascii_digit())
}

/// The panel's dot (and the sidebar's) until the player opens the panel, or until the card turns
/// out to hold no GT4 save.
pub fn new_dot(this: &mut Launcher) {
    let settings = &this.backend.settings;
    let new = settings.is_new(NEW_PROGRESS_EDITOR);
    let state = &this.card;
    if new && (state.gt4_panel.open || (state.card.is_some() && state.gt4.is_none())) {
        let mut next = settings.clone();
        next.seen.push(NEW_PROGRESS_EDITOR.into());
        if let Err(error) = this.backend.save_settings(next.clone()) {
            // Kept for this run all the same, so the dot does not try again at every frame.
            log::warn!("could not save the seen features: {error}");
            this.backend.settings.seen = next.seen;
        }
    }
    this.card.gt4_panel.new = this.backend.settings.is_new(NEW_PROGRESS_EDITOR);
}

/// Sets the game day typed in the day field; an empty field gets the save's day back.
fn apply_day(this: &mut Launcher, typed: &str) {
    let Some(Ok(editor)) = &mut this.card.gt4 else {
        return;
    };
    match typed.parse::<u32>() {
        Ok(days) if days != editor.save.days() => {
            editor.save.set_days(days);
            this.notice = None;
        }
        _ => {
            if let Some(field) = &mut this.card.day {
                field.shown.clear();
            }
        }
    }
}

/// Makes the name and day fields once, and puts the save's values in them.
pub fn fields(this: &mut Launcher, window: &mut Window, cx: &mut Context<Launcher>) {
    let Some(Ok(editor)) = &this.card.gt4 else {
        return;
    };
    let (name, days) = (editor.save.name(), editor.save.days().to_string());
    if this.card.name.is_none() {
        this.card.name = Some(Field::new(
            t("Nome", "Name"),
            valid_name,
            |this, input, event, _, cx| {
                if !matches!(event, InputEvent::Change) {
                    return;
                }
                let typed = input.read(cx).value().to_string();
                if let Some(Ok(editor)) = &mut this.card.gt4
                    && editor.save.name() != typed
                    && editor.save.set_name(&typed)
                {
                    if let Some(field) = &mut this.card.name {
                        field.shown = typed;
                    }
                    this.notice = None;
                    cx.notify();
                }
            },
            window,
            cx,
        ));
    }
    if this.card.day.is_none() {
        this.card.day = Some(Field::new(
            t("Dia", "Day"),
            valid_day,
            // The day is set on Enter or when the field loses focus, not per digit: going back
            // takes diary days out, so typing 3 on the way to 365 would empty the diary.
            |this, input, event, _, cx| {
                if !matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    return;
                }
                let typed = input.read(cx).value().to_string();
                apply_day(this, &typed);
                cx.notify();
            },
            window,
            cx,
        ));
    }
    if let Some(field) = &mut this.card.name {
        field.show(name, window, cx);
    }
    if let Some(field) = &mut this.card.day {
        field.show(days, window, cx);
    }
}

fn edit(this: &mut Launcher, cx: &mut Context<Launcher>, change: impl FnOnce(&mut Gt4Save)) {
    if let Some(Ok(editor)) = &mut this.card.gt4 {
        change(&mut editor.save);
        this.notice = None;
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
    // A day typed without Enter still counts.
    if let Some(field) = &this.card.day {
        let typed = field.input.read(cx).value().to_string();
        apply_day(this, &typed);
    }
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
    format!("{} Cr", ui::thousands(value))
}

/// The game's calendar date (the day count is in the field), its years counted from 1 as the game's own menus do (#437).
fn day(save: &Gt4Save) -> String {
    let (year, month, day) = save.date();
    let year = year - 2004;
    tr!(
        "Data no jogo: {day:02}/{month:02}, ano {year}",
        "Date in the game: {month:02}/{day:02}, year {year}"
    )
}

pub fn license_name(category: &str) -> &'static str {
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
pub fn test_name(test: &LicenseTest) -> String {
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

pub fn medal_name(medal: Medal) -> &'static str {
    match medal {
        Medal::Gold => t("Ouro", "Gold"),
        Medal::Silver => t("Prata", "Silver"),
        Medal::Bronze => t("Bronze", "Bronze"),
        Medal::Passed => t("Passou", "Passed"),
        Medal::None => t("Sem medalha", "No medal"),
    }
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
    launcher: Entity<Launcher>,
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
    launcher: &Entity<Launcher>,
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
            if let Some(field) = &state.name {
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
                    field.element(locked, p),
                ));
            }
            let current = save.credits();
            let menu_launcher = launcher.clone();
            rows.push(option_row(
                p,
                "gt4-credits",
                t("Créditos", "Credits"),
                t("Até 100.000.000", "Up to 100,000,000"),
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
            if let Some(field) = &state.day {
                rows.push(option_row(
                    p,
                    "gt4-day",
                    t("Dia do jogo", "Game day"),
                    day(save),
                    t(
                        "Digite os dias passados no jogo (0 a 9999) e aperte Enter. Avançar põe \
                         dias vazios no diário do jogo; voltar tira os dias mais recentes do \
                         diário.",
                        "Type the days gone by in the game (0 to 9999) and press Enter. Going on \
                         puts empty days in the game's diary; going back takes the latest days \
                         out of it.",
                    ),
                    field.element(locked, p),
                ));
            }
            licenses(state, save, locked, p, &launcher, &mut rows);
            if let Some(Ok(disc)) = &state.disc {
                rows.push(missions(save, disc, locked, p, &launcher));
                rows.push(special(save, disc, locked, p, &launcher));
                for (hall, events) in HALLS.iter().zip(&disc.halls) {
                    rows.push(hall_events(save, hall, events, locked, p, &launcher));
                }
                rows.push(makers(save, disc, locked, p, &launcher));
                rows.push(prizes(save, disc, locked, p, cx));
                rows.push(black_cars(save, disc, locked, p, cx));
            }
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
        t("Editar progresso", "Edit Progress"),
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
    launcher: &Entity<Launcher>,
    rows: &mut Vec<AnyElement>,
) {
    let list = match &state.disc {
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
        Some(Ok(disc)) => &disc.licenses,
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
    launcher: &Entity<Launcher>,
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
    let medals: Vec<Medal> = tests.iter().map(|t| save.medal(t)).collect();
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
                for (test, medal) in tests.iter().zip(&medals) {
                    let label = format!("{} · {}", test_name(test), medal_name(*medal));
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

/// The prize cars of the licenses, the missions, the events and the completion that the garage misses (sold), and a
/// button to have the game give them again.
fn prizes(
    save: &Gt4Save,
    disc: &Disc,
    locked: bool,
    p: &Palette,
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let missing = save.missing(disc).len();
    let waiting = save.waiting(disc);
    let hint = match (missing, waiting) {
        (0, 0) => t(
            "Os carros já ganhos estão na garagem",
            "The cars already earned are in the garage",
        )
        .to_string(),
        (0, w) => tr!(
            "{} a receber ao abrir o GT Mode",
            "{} to receive when GT Mode opens",
            w
        ),
        (m, 0) => tr!("{} fora da garagem", "{} not in the garage", m),
        (m, w) => tr!(
            "{} fora da garagem · {} a receber ao abrir o GT Mode",
            "{} not in the garage · {} to receive when GT Mode opens",
            m,
            w
        ),
    };
    option_row(
        p,
        "gt4-prizes",
        t("Carros de prêmio", "Prize cars"),
        hint,
        t(
            "Os carros das licenças, das missões, dos eventos e de 25, 50 e 100% do jogo. O jogo entrega cada um ao abrir o GT \
             Mode, um dia do jogo por carro. Um carro vendido não volta. O botão faz o jogo entregar de novo os carros \
             ganhos que não estão mais na garagem; os outros ficam como estão.",
            "The cars of the licenses, the missions, the events and 25, 50 and 100% of the game. The game gives each one when GT Mode \
             opens, one game day a car. A car sold does not come back. The button has the game give again the cars \
             earned that are no longer in the garage; the others stay as they are.",
        ),
        any(
            ui::button("gt4-prizes", t("Receber os que faltam", "Receive Missing"))
                .disabled(missing == 0 || locked)
                .on_click(cx.listener(|this, _, _, cx| {
                    let Some(Ok(disc)) = this.card.disc.clone() else {
                        return;
                    };
                    edit(this, cx, |save| save.receive_missing(&disc));
                })),
        ),
    )
}

/// The four black race cars of the used car lots, and a button that puts the missing ones in the garage.
fn black_cars(
    save: &Gt4Save,
    disc: &Disc,
    locked: bool,
    p: &Palette,
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let missing = save.missing_black(disc).len();
    option_row(
        p,
        "gt4-black-cars",
        t("Carros pretos", "Black cars"),
        match missing {
            0 => t("Os quatro estão na garagem", "All four are in the garage").to_string(),
            n => tr!("{} fora da garagem", "{} not in the garage", n),
        },
        t(
            "Mazda 787B, Nissan R92CP, Nissan R390 GT1 e Toyota GT-ONE, na pintura preta. O jogo só os vende nas lojas \
             de usados, dos dias 694 a 700 e depois a cada 700 dias. O botão põe na garagem os que faltam, novos e sem \
             custo; o dia do jogo não muda. A conquista deles fica com a etiqueta Editor.",
            "Mazda 787B, Nissan R92CP, Nissan R390 GT1 and Toyota GT-ONE, painted black. The game only sells them in \
             the used car lots, on days 694 to 700 and then every 700 days. The button puts the missing ones in the \
             garage, new and for free; the game day does not change. Their achievement gets the Editor tag.",
        ),
        any(ui::button(
            "gt4-black-cars",
            t("Receber os que faltam", "Receive Missing"),
        )
        .disabled(missing == 0 || locked)
        .on_click(cx.listener(|this, _, _, cx| {
            let Some(Ok(disc)) = this.card.disc.clone() else {
                return;
            };
            edit(this, cx, |save| save.receive_black(&disc));
        }))),
    )
}

/// The missions or the events that a menu's part completes.
enum Goal {
    Missions(Vec<usize>),
    Events(Vec<Event>),
}

impl Goal {
    fn complete(&self, save: &mut Gt4Save) {
        match self {
            Goal::Missions(units) => save.complete_missions(units),
            Goal::Events(events) => events.iter().for_each(|event| save.complete_event(event)),
        }
    }

    /// Takes the completion back; what the card already had stays.
    fn undo(&self, save: &mut Gt4Save) {
        match self {
            Goal::Missions(units) => save.undo_missions(units),
            Goal::Events(events) => events.iter().for_each(|event| save.undo_event(event)),
        }
    }
}

/// A part of a menu of what can be completed: its label, whether it is complete in the editor and on the card.
struct Completion {
    label: String,
    done: bool,
    on_card: bool,
    goal: Rc<Goal>,
}

impl Completion {
    fn missions(save: &Gt4Save, label: String, units: Vec<usize>) -> Self {
        Self {
            label,
            done: units.iter().all(|&unit| save.won(unit)),
            on_card: units.iter().all(|&unit| save.won_on_card(unit)),
            goal: Rc::new(Goal::Missions(units)),
        }
    }

    fn events(save: &Gt4Save, label: String, events: Vec<Event>) -> Self {
        Self {
            label,
            done: events.iter().all(|event| save.event_won(event)),
            on_card: events.iter().all(|event| save.event_won_on_card(event)),
            goal: Rc::new(Goal::Events(events)),
        }
    }
}

/// How far all the parts of a menu are.
#[derive(Clone, Copy)]
struct Progress {
    done: bool,
    on_card: bool,
}

impl Progress {
    fn of<'a>(parts: impl Iterator<Item = &'a Completion> + Clone) -> Self {
        Self {
            done: parts.clone().all(|part| part.done),
            on_card: parts.clone().all(|part| part.on_card),
        }
    }
}

/// Completes `goals`, or takes them back when they are `done`.
fn toggle(this: &mut Launcher, cx: &mut Context<Launcher>, goals: &[Rc<Goal>], done: bool) {
    edit(this, cx, |save| {
        for goal in goals {
            match done {
                true => goal.undo(save),
                false => goal.complete(save),
            }
        }
    });
}

/// A menu of what can be completed: everything at once, then each part. What is complete is checked, and choosing it
/// again undoes it; what the card already has is off.
fn completion_items(
    menu: PopupMenu,
    parts: &[Completion],
    launcher: &Entity<Launcher>,
) -> PopupMenu {
    let item = |label: &str, Progress { done, on_card }, goals: Vec<Rc<Goal>>| {
        choice(
            label.to_string(),
            done,
            launcher.clone(),
            move |this, cx| toggle(this, cx, &goals, done),
        )
        .disabled(on_card)
    };
    let all = parts.iter().map(|part| part.goal.clone()).collect();
    let mut menu = menu
        .min_w(px(190.))
        .scrollable(true)
        .item(item(t("Todos", "All"), Progress::of(parts.iter()), all))
        .separator();
    for part in parts {
        let progress = Progress {
            done: part.done,
            on_card: part.on_card,
        };
        menu = menu.item(item(&part.label, progress, vec![part.goal.clone()]));
    }
    menu
}

/// The button that opens a menu of what can be completed; off only when the card has it all, so that a change not yet
/// written can be undone.
fn completion_menu(
    id: &'static str,
    progress: Progress,
    locked: bool,
    menu: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
) -> AnyElement {
    let label = match progress.done {
        true => t("Tudo concluído", "All completed"),
        false => t("Escolher", "Choose"),
    };
    menu_button(id, label.to_string(), locked || progress.on_card, menu)
}

fn completion_button(
    id: &'static str,
    parts: Vec<Completion>,
    locked: bool,
    launcher: &Entity<Launcher>,
) -> AnyElement {
    let progress = Progress::of(parts.iter());
    let launcher = launcher.clone();
    completion_menu(id, progress, locked, move |menu, _, _| {
        completion_items(menu, &parts, &launcher)
    })
}

/// The driving missions, by the sets that give a car.
fn missions(
    save: &Gt4Save,
    disc: &Disc,
    locked: bool,
    p: &Palette,
    launcher: &Entity<Launcher>,
) -> AnyElement {
    let won = disc.missions.iter().filter(|&&unit| save.won(unit)).count();
    let sets = MISSION_SETS.map(|set| {
        let units = disc.missions[set.first - 1..set.last].to_vec();
        let label = tr!(
            "{} a {} · {}",
            "{} to {} · {}",
            set.first,
            set.last,
            set.car
        );
        Completion::missions(save, label, units)
    });
    option_row(
        p,
        "gt4-missions",
        t("Missões", "Driving Missions"),
        tr!(
            "{} de {} concluídas",
            "{} of {} completed",
            won,
            disc.missions.len()
        ),
        t(
            "Conclui em primeiro lugar as missões que faltam. Ao abrir o GT Mode, o jogo entrega uma vez o carro de cada \
             série completa, um dia do jogo por carro. As conquistas que dependem delas ficam com a etiqueta Editor até \
             você vencer as missões no jogo. \
             Até gravar no card, escolher de novo o que está marcado desfaz.",
            "Completes the missions left, in first place. When GT Mode opens, the game gives once the car of each \
             complete set, one game day a car. Achievements that depend on them carry the Editor tag until you win the \
             missions in the game. Until Save to Card, choosing a checked one again undoes it.",
        ),
        completion_button("gt4-missions", sets.into(), locked, launcher),
    )
}

/// The Special Condition events, by level.
fn special(
    save: &Gt4Save,
    disc: &Disc,
    locked: bool,
    p: &Palette,
    launcher: &Entity<Launcher>,
) -> AnyElement {
    let levels = ["Easy", "Normal", "Hard"].into_iter().zip(&disc.special);
    let parts = levels.map(|(level, events)| {
        let won = won(save, events);
        let label = tr!("{} · {} de {}", "{} · {} of {}", level, won, events.len());
        Completion::events(save, label, events.clone())
    });
    option_row(
        p,
        "gt4-special",
        t("Eventos Special Condition", "Special Condition events"),
        tr!(
            "{} de {} vencidos",
            "{} of {} won",
            disc.special
                .iter()
                .map(|events| won(save, events))
                .sum::<usize>(),
            disc.special.iter().map(Vec::len).sum::<usize>()
        ),
        t(
            "Vence as corridas que faltam dos eventos do nível. Ao abrir o GT Mode, o jogo entrega o carro de cada evento, \
             um dia do jogo por carro. Um evento já vencido fica como está. As conquistas que dependem deles ficam com a \
             etiqueta Editor até você vencer os eventos no jogo. \
             Até gravar no card, escolher de novo o que está marcado desfaz.",
            "Wins the races left in the level's events. When GT Mode opens, the game gives each event's car, one game day \
             a car. An event already won stays as it is. Achievements that depend on them carry the Editor tag until \
             you win the events in the game. \
             Until Save to Card, choosing a checked one again undoes it.",
        ),
        completion_button("gt4-special", parts.collect(), locked, launcher),
    )
}

/// How many of `events` are won.
fn won(save: &Gt4Save, events: &[Event]) -> usize {
    events.iter().filter(|event| save.event_won(event)).count()
}

/// The events of a hall, or of a country's makers, one by one.
fn event_parts(save: &Gt4Save, hall: &Hall, events: &[Event]) -> Vec<Completion> {
    let events = hall.events.iter().zip(events);
    let part = |(listed, event): (&HallEvent, &Event)| {
        Completion::events(save, listed.name.to_string(), vec![event.clone()])
    };
    events.map(part).collect()
}

fn events_help() -> &'static str {
    t(
        "Vence todas as corridas do evento e, num campeonato, também o título. Ao abrir o GT Mode, o jogo entrega o carro \
         de cada evento, um dia do jogo por carro. Um evento já vencido fica como está. As conquistas que dependem deles \
         ficam com a etiqueta Editor até você vencer os eventos no jogo. \
         Até gravar no card, escolher de novo o que está marcado desfaz.",
        "Wins every race of the event and, in a championship, the title too. When GT Mode opens, the game gives each \
         event's car, one game day a car. An event already won stays as it is. Achievements that depend on them carry the \
         Editor tag until you win the events in the game. \
         Until Save to Card, choosing a checked one again undoes it.",
    )
}

/// The name of a hall of [`HALLS`], or of a country of [`MAKERS`].
pub fn hall_name(set: &str) -> &'static str {
    match set {
        "beginner" => t("Eventos Beginner", "Beginner events"),
        "professional" => t("Eventos Professional", "Professional events"),
        "extreme" => t("Eventos Extreme", "Extreme events"),
        "endurance" => t("Eventos Endurance", "Endurance events"),
        "japanese" => t("Eventos japoneses", "Japanese events"),
        "american" => t("Eventos americanos", "American events"),
        "european" => t("Eventos europeus", "European events"),
        "makers-japan" => t("Japão", "Japan"),
        "makers-germany" => t("Alemanha", "Germany"),
        "makers-united-kingdom" => t("Reino Unido", "United Kingdom"),
        "makers-united-states" => t("Estados Unidos", "United States"),
        "makers-france" => t("França", "France"),
        "makers-italy" => t("Itália", "Italy"),
        "makers-korea" => t("Coreia do Sul", "South Korea"),
        _ => "",
    }
}

/// The events of a hall.
fn hall_events(
    save: &Gt4Save,
    hall: &Hall,
    events: &[Event],
    locked: bool,
    p: &Palette,
    launcher: &Entity<Launcher>,
) -> AnyElement {
    option_row(
        p,
        hall.set,
        hall_name(hall.set),
        tr!(
            "{} de {} vencidos",
            "{} of {} won",
            won(save, events),
            events.len()
        ),
        events_help(),
        completion_button(hall.set, event_parts(save, hall, events), locked, launcher),
    )
}

/// The makers' events: all of them, or a menu a country.
fn makers(
    save: &Gt4Save,
    disc: &Disc,
    locked: bool,
    p: &Palette,
    launcher: &Entity<Launcher>,
) -> AnyElement {
    let count = disc.makers.iter().map(Vec::len).sum::<usize>();
    let all_won: usize = disc.makers.iter().map(|events| won(save, events)).sum();
    let countries: Vec<_> = MAKERS
        .iter()
        .zip(&disc.makers)
        .map(|(hall, events)| {
            let label = tr!(
                "{} · {} de {}",
                "{} · {} of {}",
                hall_name(hall.set),
                won(save, events),
                events.len()
            );
            (label, Rc::new(event_parts(save, hall, events)))
        })
        .collect();
    let progress = Progress::of(countries.iter().flat_map(|(_, parts)| parts.iter()));
    let launcher = launcher.clone();
    let menu = move |menu: PopupMenu, window: &mut Window, cx: &mut Context<PopupMenu>| {
        let all: Vec<_> = countries
            .iter()
            .flat_map(|(_, parts)| parts.iter().map(|part| part.goal.clone()))
            .collect();
        let to = launcher.clone();
        // No check mark slot here, as a submenu's label has none: the label says that it undoes.
        let label = match progress.done {
            true => t("Desfazer todos", "Undo All"),
            false => t("Todos", "All"),
        };
        let everything = PopupMenuItem::new(label).on_click(move |_, _, cx| {
            to.update(cx, |this, cx| toggle(this, cx, &all, progress.done))
        });
        let mut menu = menu.min_w(px(190.)).item(everything).separator();
        for (label, parts) in &countries {
            let (parts, launcher) = (parts.clone(), launcher.clone());
            menu = menu.submenu(label.clone(), window, cx, move |menu, _, _| {
                completion_items(menu, &parts, &launcher)
            });
        }
        menu
    };
    option_row(
        p,
        "gt4-makers",
        t("Eventos das montadoras", "Makers' events"),
        tr!("{} de {} vencidos", "{} of {} won", all_won, count),
        events_help(),
        completion_menu("gt4-makers", progress, locked, menu),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_take_up_to_four_digits() {
        assert!(valid_day("") && valid_day("365") && valid_day("9999"));
        assert!(!valid_day("10000") && !valid_day("-1") && !valid_day("3 6"));
    }

    #[test]
    fn credits_read_as_the_game_shows_them() {
        let text = credits(71_845);
        assert!(text == "71.845 Cr" || text == "71,845 Cr");
        assert!(credits(999).starts_with("999 "));
    }
}
