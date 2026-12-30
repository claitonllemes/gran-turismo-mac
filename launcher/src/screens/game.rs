//! The Game section of Settings, laid out by importance like Video and Memory card (#202): one
//! panel with the game's state and the one action that matters on top and, under a divider, the
//! space the launcher's files take in a segmented bar; then the gameplay options kept in the
//! game's `options.txt` (#231), Manage data (#264: save states one by one, old shader files and the
//! shader cache) and the ISO and Uninstall, each in a folded panel. The versions are in the
//! sidebar's About popover.

use gpui::{
    AnyElement, Context, ElementId, FontWeight, Hsla, InteractiveElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px, relative,
    rgb,
};
use gpui_component::Disableable;
use gpui_component::button::ButtonVariants;
use gpui_component::menu::{DropdownMenu, PopupMenuItem};
use gpui_component::switch::Switch;
use gpui_component::tooltip::Tooltip;

use prep::i18n::t;
use prep::tr;

use super::settings::{fold, option_row};
use super::video::{menu_button, menu_line};
use crate::app::{Launcher, Removal};
use crate::art::Icon;
use crate::data::{Fit, Part, StateFile, Usage, bytes};
use crate::state::Busy;
use crate::theme::{Palette, Tone};
use crate::ui::{self, any, muted, note, small};

/// Called when the section opens: reads the gameplay options from `options.txt`, which the game's
/// own menu may have changed, and measures the storage.
pub fn on_enter(this: &mut Launcher, cx: &mut Context<Launcher>) {
    this.arcade_courses = crate::options::arcade_courses(&this.backend.root);
    this.skip_intro = crate::options::skip_intro(&this.backend.root);
    this.car_data = crate::options::car_data(&this.backend.root);
    this.race_laps = crate::options::race_laps(&this.backend.root);
    this.short_series = crate::options::short_series(&this.backend.root);
    this.arcade_laps = crate::options::arcade_laps(&this.backend.root);
    this.classics_1979 = crate::options::classics_1979(&this.backend.root);
    this.won_any_car = crate::options::won_any_car(&this.backend.root);
    this.event_garage = crate::options::event_garage(&this.backend.root);
    measure(this, cx);
}

/// Measures the space the launcher's files take, on the background executor, and redraws.
/// Called when the section opens and after each status check while it is on screen.
pub fn measure(this: &mut Launcher, cx: &mut Context<Launcher>) {
    let root = this.backend.root.clone();
    let task = cx
        .background_executor()
        .spawn(async move { (crate::data::usage(&root), crate::data::manage(&root)) });
    cx.spawn(async move |this, cx| {
        let (usage, manage) = task.await;
        let _ = this.update(cx, |this, cx| {
            this.game_usage = Some(usage);
            this.game_manage = Some(manage);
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
    vec![
        any(panel),
        gameplay(this, p, cx),
        manage_data(this, p, cx),
        advanced(this, p, cx),
    ]
}

/// Options the game has no setting for, kept in `options.txt` with the in-game menu's own (epic
/// #132): Skip the intro (#277), Every course in Arcade (#231) and Real car data (#419). The game writes that file
/// while it runs, so the switches wait for it to close; its menu has the Arcade row.
fn gameplay(this: &Launcher, p: &Palette, cx: &mut Context<Launcher>) -> AnyElement {
    let on = this.arcade_courses;
    let playing = this.backend.busy == Busy::Playing;
    let intro_label = t("Pular a intro", "Skip the intro");
    let intro_switch = Switch::new("skip-intro")
        .checked(this.skip_intro)
        .color(p.ink)
        .disabled(playing)
        .accessibility_label(intro_label)
        .on_click(cx.listener(|this, on: &bool, _, cx| {
            let on = *on;
            let result =
                crate::options::set_skip_intro(&this.backend.root, on).map_err(|e| e.to_string());
            if result.is_ok() {
                this.skip_intro = on;
            }
            this.attempt(result, cx);
        }));
    let intro_row = option_row(
        p,
        "skip-intro",
        intro_label,
        if playing {
            t(
                "O jogo está aberto: a mudança vale a partir da próxima vez que ele abrir.",
                "The game is open: a change applies from the next time it opens.",
            )
        } else {
            t(
                "O jogo abre direto onde o save parou, sem o filme de abertura nem a tela de título.",
                "The game opens straight where the save left off, without the opening movie or the title screen.",
            )
        },
        t(
            "Vale quando o jogo carrega um save do memory card ao abrir. O save não muda: \
             desligado, o filme volta. Num memory card sem save, o filme toca como no PS2.",
            "It applies when the game loads a save from the memory card as it opens. The save \
             does not change: off, the movie is back. On a memory card with no save, the movie \
             plays as on a PS2.",
        ),
        any(intro_switch),
    );
    let label = t("Todos os circuitos no Arcade", "Every course in Arcade");
    let switch = Switch::new("arcade-courses")
        .checked(on)
        .color(p.ink)
        .disabled(playing)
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
    let cars_label = t("Dados reais dos carros", "Real car data");
    let cars_switch = Switch::new("car-data")
        .checked(this.car_data)
        .color(p.ink)
        .disabled(playing)
        .accessibility_label(cars_label)
        .on_click(cx.listener(|this, on: &bool, _, cx| {
            let on = *on;
            let result =
                crate::options::set_car_data(&this.backend.root, on).map_err(|e| e.to_string());
            if result.is_ok() {
                this.car_data = on;
            }
            this.attempt(result, cx);
        }));
    let cars_row = option_row(
        p,
        "car-data",
        cars_label,
        if playing {
            t(
                "O jogo está aberto: a mudança vale a partir da próxima vez que ele abrir.",
                "The game is open: a change applies from the next time it opens.",
            )
        } else {
            t(
                "13 carros com peso ou distribuição de peso errados no disco usam os números do carro real.",
                "13 cars whose weight or weight distribution is wrong on the disc use the real car's figures.",
            )
        },
        t(
            "Licenças, missões e replays abertos do memory card ficam como no disco. Um replay \
             salvo com a opção ligada pode não repetir a corrida se tiver um desses carros.",
            "License tests, missions and replays opened from the memory card stay as on the \
             disc. A replay saved with the option on may not repeat the race if one of these \
             cars is in it.",
        ),
        any(cars_switch),
    );
    let laps = format!("x{}", this.race_laps);
    let changed: Vec<&str> = [
        (this.skip_intro, t("Sem intro", "No intro")),
        (on, t("Todos os circuitos", "Every course")),
        (this.car_data, t("Dados reais", "Real car data")),
        (this.race_laps != 1, laps.as_str()),
        (
            this.short_series,
            t("Campeonatos curtos", "Shorter championships"),
        ),
        (this.arcade_laps, t("99 voltas", "99 laps")),
        (
            this.classics_1979,
            t("Clássicos até 1979", "Classics up to 1979"),
        ),
        (
            this.won_any_car,
            t("Qualquer carro se já venceu", "Any car once won"),
        ),
        (
            this.event_garage,
            t("Garagem no evento", "Garage in the events"),
        ),
    ]
    .into_iter()
    .filter_map(|(on, name)| on.then_some(name))
    .collect();
    let summary = if changed.is_empty() {
        t("Como no PS2", "As on a PS2").to_string()
    } else {
        changed.join(" · ")
    };
    fold(
        p,
        "game-gameplay",
        Icon::Game,
        t("Jogabilidade", "Gameplay"),
        summary,
        &this.game_gameplay,
        data_group,
        0,
        vec![
            intro_row,
            row,
            arcade_laps_row(this, p, playing, cx),
            race_laps_row(this, p, playing, cx),
            short_series_row(this, p, playing, cx),
            classics_row(this, p, playing, cx),
            won_any_car_row(this, p, playing, cx),
            event_garage_row(this, p, playing, cx),
            cars_row,
        ],
        cx,
    )
}

/// The hint of an option the game reads as it opens, or, with the game open, when a change applies.
fn start_hint(playing: bool, hint: &'static str) -> &'static str {
    if playing {
        t(
            "O jogo está aberto: a mudança vale a partir da próxima vez que ele abrir.",
            "The game is open: a change applies from the next time it opens.",
        )
    } else {
        hint
    }
}

/// Up to 99 laps in Arcade (#420).
fn arcade_laps_row(
    this: &Launcher,
    p: &Palette,
    playing: bool,
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let label = t("Até 99 voltas no Arcade", "Up to 99 laps in Arcade");
    let switch = Switch::new("arcade-laps")
        .checked(this.arcade_laps)
        .color(p.ink)
        .disabled(playing)
        .accessibility_label(label)
        .on_click(cx.listener(|this, on: &bool, _, cx| {
            let on = *on;
            let result =
                crate::options::set_arcade_laps(&this.backend.root, on).map_err(|e| e.to_string());
            if result.is_ok() {
                this.arcade_laps = on;
            }
            this.attempt(result, cx);
        }));
    option_row(
        p,
        "arcade-laps",
        label,
        start_hint(
            playing,
            t(
                "O número de voltas do Arcade, no menu Options do jogo, vai até 99 em vez de 50.",
                "Arcade's number of laps, in the game's Options menu, goes up to 99 instead of 50.",
            ),
        ),
        t(
            "Vale também para a batalha de 2 jogadores. O número é escolhido no jogo, como antes, e \
             fica no save. O GT Mode não muda.",
            "It applies to the 2 player battle too. The number is chosen in the game, as before, \
             and stays in the save. GT Mode does not change.",
        ),
        any(switch),
    )
}

/// The lap multiplier of GT Mode (#420).
fn race_laps_row(
    this: &Launcher,
    p: &Palette,
    playing: bool,
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let label = t("Voltas no GT Mode", "Laps in GT Mode");
    let name = |laps: u32| match laps {
        1 => t("Como no PS2", "As on a PS2").to_string(),
        _ => format!("x{laps}"),
    };
    let (current, muted, launcher) = (this.race_laps, p.muted, cx.entity());
    let menu = menu_button(
        "race-laps",
        name(current),
        format!("{label}: {}", name(current)),
        playing,
    )
    .dropdown_menu(move |menu, _, _| {
        (1..=crate::options::MAX_RACE_LAPS).fold(menu.min_w(px(160.)), |menu, laps| {
            let launcher = launcher.clone();
            menu.item(
                PopupMenuItem::element(move |_, _| {
                    menu_line(laps == current, name(laps), None, muted)
                })
                .on_click(move |_, _, cx| {
                    launcher.update(cx, |this, cx| {
                        let result = crate::options::set_race_laps(&this.backend.root, laps)
                            .map_err(|e| e.to_string());
                        if result.is_ok() {
                            this.race_laps = laps;
                        }
                        this.attempt(result, cx);
                    });
                }),
            )
        })
    });
    option_row(
        p,
        "race-laps",
        label,
        start_hint(
            playing,
            t(
                "Multiplica as voltas das corridas, e o prêmio em dinheiro na mesma proporção.",
                "Multiplies the laps of the races, and the prize money in proportion.",
            ),
        ),
        t(
            "Vale para os eventos e os Special Condition Events, até 255 voltas. As corridas de \
             resistência, a 1,000 Miles! e a Formula GT ficam como no disco, e as licenças e \
             missões também. Um replay sempre tem as voltas da corrida em que foi gravado.",
            "It applies to the events and the Special Condition Events, up to 255 laps. The \
             endurance races, 1,000 Miles! and Formula GT stay as on the disc, and so do the \
             licence tests and missions. A replay always has the laps of the race it was recorded in.",
        ),
        any(menu),
    )
}

/// Classic events up to 1979 (#423).
fn classics_row(
    this: &Launcher,
    p: &Palette,
    playing: bool,
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let label = t("Clássicos até 1979", "Classic events up to 1979");
    let switch = Switch::new("classics-1979")
        .checked(this.classics_1979)
        .color(p.ink)
        .disabled(playing)
        .accessibility_label(label)
        .on_click(cx.listener(|this, on: &bool, _, cx| {
            let on = *on;
            let result = crate::options::set_classics_1979(&this.backend.root, on)
                .map_err(|e| e.to_string());
            if result.is_ok() {
                this.classics_1979 = on;
            }
            this.attempt(result, cx);
        }));
    option_row(
        p,
        "classics-1979",
        label,
        start_hint(
            playing,
            t(
                "Os eventos de clássicos aceitam carros de até 1979, em vez de 1970.",
                "The classic events take cars up to 1979 instead of 1970.",
            ),
        ),
        t(
            "Vale para o World Classics e o Europe Classic Car League. São mais 23 carros, 11 deles europeus. Os rivais não mudam.",
            "It applies to World Classics and the Europe Classic Car League. 23 more cars can enter, 11 of them European. The rivals do not change.",
        ),
        any(switch),
    )
}

/// Any car in a single race already won (#423).
fn won_any_car_row(
    this: &Launcher,
    p: &Palette,
    playing: bool,
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let label = t(
        "Qualquer carro em corrida já vencida",
        "Any car in a race already won",
    );
    let switch = Switch::new("won-any-car")
        .checked(this.won_any_car)
        .color(p.ink)
        .disabled(playing)
        .accessibility_label(label)
        .on_click(cx.listener(|this, on: &bool, _, cx| {
            let on = *on;
            let result =
                crate::options::set_won_any_car(&this.backend.root, on).map_err(|e| e.to_string());
            if result.is_ok() {
                this.won_any_car = on;
            }
            this.attempt(result, cx);
        }));
    option_row(
        p,
        "won-any-car",
        label,
        start_hint(
            playing,
            t(
                "Uma corrida que você já venceu aceita qualquer carro da garagem.",
                "A race you already won takes any car in the garage.",
            ),
        ),
        t(
            "Vale para corridas avulsas: os campeonatos mantêm as regras, porque dão o carro de prêmio a cada vitória. Pneus e licença continuam exigidos. Se você apagar as vitórias de um evento para ganhar o carro de novo, as regras voltam na próxima vez que abrir o evento. Uma vitória assim não conta para as conquistas sobre o jeito de vencer.",
            "It applies to single races: championships keep their rules, because they give their prize car on every win. Tires and license are still asked for. If you clear an event's wins to get its car again, the rules are back the next time you open it. A win like this does not count for the achievements about how a race is won.",
        ),
        any(switch),
    )
}

/// The Garage button on an event's page (#426).
fn event_garage_row(
    this: &Launcher,
    p: &Palette,
    playing: bool,
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let label = t("Garagem na página do evento", "Garage on the event's page");
    let switch = Switch::new("event-garage")
        .checked(this.event_garage)
        .color(p.ink)
        .disabled(playing)
        .accessibility_label(label)
        .on_click(cx.listener(|this, on: &bool, _, cx| {
            let on = *on;
            let result =
                crate::options::set_event_garage(&this.backend.root, on).map_err(|e| e.to_string());
            if result.is_ok() {
                this.event_garage = on;
            }
            this.attempt(result, cx);
        }));
    option_row(
        p,
        "event-garage",
        label,
        start_hint(
            playing,
            t(
                "Um botão Garage nas regras do evento, para trocar de carro sem voltar para casa.",
                "A Garage button on the event's rules, to change car without going back Home.",
            ),
        ),
        t(
            "Abre a garagem do próprio jogo. Ao entrar em um carro, ou ao sair da garagem, você volta para o mesmo evento. O jogo salva a troca no memory card, como faz na garagem de casa.",
            "It opens the game's own garage. Getting in a car, or leaving the garage, takes you back to the same event. The game saves the change to the memory card, as it does in Home's garage.",
        ),
        any(switch),
    )
}

/// Shorter 1,000 Miles! and Formula GT (#420).
fn short_series_row(
    this: &Launcher,
    p: &Palette,
    playing: bool,
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let label = t(
        "Campeonatos longos mais curtos",
        "Shorter long championships",
    );
    let switch = Switch::new("short-series")
        .checked(this.short_series)
        .color(p.ink)
        .disabled(playing)
        .accessibility_label(label)
        .on_click(cx.listener(|this, on: &bool, _, cx| {
            let on = *on;
            let result =
                crate::options::set_short_series(&this.backend.root, on).map_err(|e| e.to_string());
            if result.is_ok() {
                this.short_series = on;
            }
            this.attempt(result, cx);
        }));
    option_row(
        p,
        "short-series",
        label,
        start_hint(
            playing,
            t(
                "A 1,000 Miles! e a Formula GT têm um quinto das voltas e do prêmio em dinheiro.",
                "1,000 Miles! and Formula GT have a fifth of the laps and of the prize money.",
            ),
        ),
        t(
            "A 1,000 Miles! passa de 25, 95, 99 e 35 voltas para 5, 19, 20 e 7. O número de \
             corridas, os carros de prêmio e a contagem de 100% não mudam.",
            "1,000 Miles! goes from 25, 95, 99 and 35 laps to 5, 19, 20 and 7. The number of \
             races, the prize cars and the 100% count do not change.",
        ),
        any(switch),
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
        Busy::Updating => (
            t("Atualizando o launcher", "Updating the launcher").into(),
            Some(super::updates::step(this)),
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

/// "Slot 2", or the file's name for one the in-game menu does not know.
pub fn state_label(file: &StateFile) -> String {
    match file.slot {
        Some(slot) => format!("Slot {slot}"),
        None => file.name.clone(),
    }
}

/// When the state was saved, in the Mac's time, as the Memory card screen writes dates.
fn saved_at(file: &StateFile) -> Option<String> {
    let (year, month, day, hour, minute) = super::card::local(file.saved?)?;
    Some(tr!(
        "{day:02}/{month:02}/{year}, {hour:02}:{minute:02}",
        "{year}-{month:02}-{day:02} {hour:02}:{minute:02}"
    ))
}

/// What the file is to the game now, under its name.
fn fit_label(fit: Fit) -> &'static str {
    match fit {
        Fit::Loads => t("Carrega no jogo", "Loads in the game"),
        Fit::OtherInstall => t(
            "De outra versão do jogo: o menu não carrega",
            "From another version of the game: the menu will not load it",
        ),
        Fit::NotInstalled => t("O jogo não está instalado", "The game is not installed"),
        Fit::NotASlot => t(
            "Não é um slot do menu do jogo",
            "Not a slot of the in-game menu",
        ),
    }
}

/// "3 save states".
fn states_count(n: usize) -> String {
    if n == 1 {
        t("1 save state", "1 save state").into()
    } else {
        tr!("{n} save states", "{n} save states")
    }
}

/// A group's name inside the panel, in the panels' small caps.
fn heading(p: &Palette, text: &'static str) -> AnyElement {
    any(div()
        .pt(px(14.))
        .pb(px(2.))
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(p.muted)
        .child(text.to_uppercase()))
}

/// What the launcher keeps that it can clear in parts (#264): the save states one by one, the
/// renderer's old shader files and its cache; folded, its line counts the states. What
/// the player's own files and the game's records take is listed without an action here: the
/// colour LUTs are managed in Video, and the records make the next install complete.
fn manage_data(this: &Launcher, p: &Palette, cx: &mut Context<Launcher>) -> AnyElement {
    let idle = this.backend.busy == Busy::Idle;
    let title = t("Gerenciar dados", "Manage data");
    let Some(data) = this.game_manage.as_ref() else {
        return fold(
            p,
            "game-data",
            Icon::Save,
            title,
            t("Medindo", "Measuring").to_string(),
            &this.game_data,
            data_group,
            1,
            vec![any(muted(p, t("Medindo", "Measuring")).py(px(8.)))],
            cx,
        );
    };
    let summary = if data.states.is_empty() {
        t("Nenhum save state", "No save states").to_string()
    } else {
        format!(
            "{} · {}",
            states_count(data.states.len()),
            bytes(data.states.iter().map(|file| file.bytes).sum())
        )
    };

    let mut rows = vec![heading(p, t("Save states", "Save states"))];
    if data.states.is_empty() {
        rows.push(any(
            muted(p, t("Nenhum save state.", "No save states.")).py(px(8.))
        ));
    }
    for file in &data.states {
        let delete = file.clone();
        let detail = match saved_at(file) {
            Some(when) => format!("{when} · {}", fit_label(file.fit)),
            None => fit_label(file.fit).to_string(),
        };
        rows.push(any(div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(16.))
            .py(px(10.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(div().text_size(px(14.)).truncate().child(state_label(file)))
                    .child(small(p, detail).truncate()),
            )
            .child(
                muted(p, bytes(file.bytes))
                    .text_size(px(13.))
                    .w(px(70.))
                    .flex_none(),
            )
            .child(
                ui::destructive_button(
                    p,
                    ElementId::Name(format!("state-delete-{}", file.name).into()),
                    t("Excluir", "Delete"),
                )
                .disabled(!idle)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.trash_states(vec![delete.clone()], cx);
                })),
            )));
    }
    let unusable: Vec<StateFile> = data
        .states
        .iter()
        .filter(|file| matches!(file.fit, Fit::OtherInstall | Fit::NotASlot))
        .cloned()
        .collect();
    if !unusable.is_empty() {
        let size = bytes(unusable.iter().map(|file| file.bytes).sum());
        rows.push(option_row(
            p,
            "game-states-unusable",
            t("Os que não carregam", "The ones that cannot load"),
            tr!(
                "{} · {size}, de outra versão do jogo ou fora dos slots.",
                "{} · {size}, from another version of the game or outside the slots.",
                states_count(unusable.len())
            ),
            t(
                "Cada atualização do jogo muda a versão e o menu recusa os slots de antes, mas \
                 eles continuam no disco até você salvar por cima. Vão para a Lixeira; os que \
                 carregam ficam.",
                "Each game update changes the version and the menu refuses the slots from \
                 before, but they stay on disk until you save over them. They go to the Trash; \
                 the ones that load stay.",
            ),
            any(
                ui::destructive_button(p, "game-states-unusable", t("Excluir", "Delete"))
                    .disabled(!idle)
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.trash_states(unusable.clone(), cx)),
                    ),
            ),
        ));
    }

    rows.push(heading(p, t("Cache", "Cache")));
    rows.push(option_row(
        p,
        "game-stale-shaders",
        t("Shaders antigos", "Old shader files"),
        if data.stale.is_empty() {
            t("Nenhum.", "None.").to_string()
        } else {
            tr!(
                "{} de versões anteriores do jogo.",
                "{} from earlier versions of the game.",
                bytes(data.stale_bytes)
            )
        },
        t(
            "Cada atualização que muda um shader deixa o arquivo antigo no cache. Fica o mais \
             recente de cada tipo, o que o jogo usa agora.",
            "Each update that changes a shader leaves the old file in the cache. The newest of \
             each kind, the one the game uses now, stays.",
        ),
        any(
            ui::destructive_button(p, "game-stale-shaders", t("Limpar", "Clear"))
                .disabled(!idle || data.stale.is_empty())
                .on_click(
                    cx.listener(|this, _, _, cx| this.remove_data(Removal::StaleShaders, cx)),
                ),
        ),
    ));
    rows.push(option_row(
        p,
        "game-shaders",
        t("Cache de shaders", "Shader cache"),
        if data.shaders == 0 {
            t("Vazio.", "Empty.").to_string()
        } else {
            tr!(
                "{}. O próximo início compila de novo.",
                "{}. The next start compiles it again.",
                bytes(data.shaders)
            )
        },
        t(
            "O renderer guarda aqui os shaders já compilados. Sem eles, o primeiro início do \
             jogo leva alguns minutos; depois volta a ser rápido.",
            "The renderer keeps its compiled shaders here. Without them the first game start \
             takes a few minutes; after that it is fast again.",
        ),
        any(
            ui::destructive_button(p, "game-shaders", t("Limpar", "Clear"))
                .disabled(!idle || data.shaders == 0)
                .on_click(cx.listener(|this, _, _, cx| this.remove_data(Removal::Shaders, cx))),
        ),
    ));
    rows.push(heading(p, t("Só informação", "For information")));
    rows.push(option_row(
        p,
        "game-luts",
        t("Looks de cor", "Colour looks"),
        t(
            "Os arquivos .cube de luts/, incluindo os seus. Gerencie em Vídeo.",
            "The .cube files in luts/, yours included. Manage them in Video.",
        ),
        t(
            "Nenhuma limpeza daqui mexe nos seus arquivos .cube.",
            "No cleaning here touches your .cube files.",
        ),
        any(muted(p, bytes(data.luts))),
    ));
    rows.push(option_row(
        p,
        "game-recorded",
        t("Anotado pelo jogo", "Recorded by the game"),
        t(
            "entries.txt, misses.txt e vu1/: tornam a próxima instalação completa.",
            "entries.txt, misses.txt and vu1/: they make the next install complete.",
        ),
        t(
            "Só Apagar todos os dados leva isso.",
            "Only Delete All Data removes this.",
        ),
        any(muted(p, bytes(data.recorded))),
    ));

    fold(
        p,
        "game-data",
        Icon::Save,
        title,
        summary,
        &this.game_data,
        data_group,
        1,
        rows,
        cx,
    )
}

/// Game's foldable panels in order: opening one folds the others.
fn data_group(this: &mut Launcher) -> Vec<&mut crate::screens::settings::Fold> {
    vec![
        &mut this.game_gameplay,
        &mut this.game_data,
        &mut this.game_advanced,
    ]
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
        data_group,
        2,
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
