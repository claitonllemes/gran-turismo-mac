//! The Career page, reached from the book on Home: the save on the memory card read against the player's disc, in three
//! sections. Cars (#427) has the game's 722 cars, the ones owned and where to get the others; Events (#429) what is won and
//! what is left, the prize cars, the rules and the cars of the garage that can enter; Diary (#430) the summary, the
//! milestones, the speed tests and the days.
//!
//! It looks as Achievements does: on top the section's number, the largest thing on the page, and a drawing; below, the
//! section's groups on the left and the lines of the chosen one, or of what is typed in the search, on the right. A line is a
//! [`tile`] whose icon and colour say what it is, its name, a detail in gray and, at the right, a number or a mark. The
//! diary's days are the career's, never the game's calendar, whose year says nothing to the player.
//!
//! Nothing is written: the page shows the last save, read when it opens and when the window comes back to the front. The
//! disc is read once.

mod machine;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use gpui::{
    AnyElement, AppContext, Context, Entity, FontWeight, Hsla, InteractiveElement, ObjectFit,
    ParentElement, ScrollHandle, SharedString, Stateful, StatefulInteractiveElement, Styled,
    StyledImage, Subscription, Window, canvas, div, img, point, prelude::FluentBuilder, px,
    relative,
};
use gpui_component::FocusableExt;
use gpui_component::input::{Input, InputEvent, InputState};
use prep::i18n::t;
use prep::tr;

use crate::app::Launcher;
use crate::art::{Icon, Shade};
use crate::memcard::gt4::disc::MISSION_SETS;
use crate::memcard::gt4::halls::{HALLS, MAKERS};
use crate::memcard::gt4::world::{Car, Rules};
use crate::memcard::gt4::{
    Disc, Entry, Event, FIRST_DAY, Gt4Save, Happened, License, Medal, Owned, World,
};
use crate::speed_tests::Runs;
use crate::state::CardFiles;
use crate::theme::Palette;
use crate::ui::{self, any, muted, small};

use super::card::gt4::{hall_name, license_name, medal_name, test_name};

const BAR_H: f32 = 52.;
/// The top, with the sections, the number and the car.
const TOP_H: f32 = 218.;
/// Where the number starts, under the sections' names.
const NUMBER_Y: f32 = BAR_H + 58.;
/// The left column's width, in a window with room and in a narrow one.
const SIDE_W: (f32, f32) = (300., 216.);
/// The page's width under which it is narrow.
const NARROW: f32 = 960.;
const ROW_X: f32 = 14.;
const ROW_H: f32 = 56.;
/// The rows drawn above and below the ones in view, so the controller always has a next one to go to.
const SPARE: usize = 6;
/// The most events a search shows.
const FOUND: usize = 80;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Section {
    #[default]
    Cars,
    Events,
    Diary,
}

/// What of the cars or the events shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Only {
    #[default]
    All,
    /// Missing cars, events left.
    Left,
    /// Owned cars, events won.
    Done,
}

/// The save and the disc, worked out for the page.
struct Career {
    /// The game's day, 1 the first one.
    today: u32,
    cars: Vec<CarLine>,
    events: Vec<EventGroup>,
    /// Races won of the 589 that Home's "Complete" counts.
    complete: (usize, usize),
    /// The ones won by what they are: the halls' events, the makers', Special Condition and the missions.
    won: [usize; 4],
    summary: Summary,
    /// Newest first.
    days: Vec<Day>,
}

struct CarLine {
    maker: &'static str,
    owned: bool,
    /// In a used car lot today.
    lot: bool,
    name: String,
    /// Where it comes from, or how many are in the garage.
    detail: String,
    /// The kilometers of an owned one, the dealer's price of another.
    note: String,
    icon: Icon,
}

struct EventGroup {
    name: String,
    icon: Icon,
    events: Vec<EventLine>,
}

struct EventLine {
    won: bool,
    name: String,
    /// The prize car's name.
    prize: Option<String>,
    /// A license test's medal.
    medal: Option<Medal>,
    detail: String,
    note: String,
    /// What shows when it is open: the rules, a chip each, a medal's with its place.
    chips: Vec<(String, Option<usize>)>,
    /// Who can enter, or a mission set's rule: what it says and the names under it.
    text: Option<(String, String)>,
}

/// A card of the summary.
struct Total {
    icon: Icon,
    name: &'static str,
    number: String,
    /// What comes after the number, smaller.
    unit: String,
    /// The line under it; a part with a medal's place has its dot before it.
    note: Vec<(Option<usize>, String)>,
}

/// Something the career did for the first time, or a round number of it.
#[derive(Debug, PartialEq)]
struct Milestone {
    /// The career's day.
    day: u32,
    icon: Icon,
    what: String,
    /// The race or the car.
    name: String,
}

/// The diary's first groups.
struct Summary {
    /// The diary no longer has the career's first days, so it has no milestones.
    lost_start: bool,
    /// The best cars of each machine test, as the save keeps them.
    tests: [Vec<machine::Run>; 4],
    totals: Vec<Total>,
    milestones: Vec<Milestone>,
}

/// What a day of the diary was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Race,
    Mission,
    License,
    Prize,
    Bought,
    Sold,
    Part,
    Run,
}

impl Kind {
    fn icon(self) -> Icon {
        match self {
            Kind::Race => Icon::Race,
            Kind::Mission => Icon::Mission,
            Kind::License => Icon::License,
            Kind::Prize => Icon::Prize,
            Kind::Bought => Icon::Bought,
            Kind::Sold => Icon::Sold,
            Kind::Part => Icon::Wrench,
            Kind::Run => Icon::Practice,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Day {
    /// The career's day, 1 the first one.
    number: u32,
    kind: Kind,
    name: String,
    detail: String,
}

/// The diary's groups after the summary: their names, icons and kinds of day; the first has every day.
/// The diary's groups before the ones of days: the summary, then these.
const MILESTONES: usize = 1;
const TESTS: usize = 2;
const DAYS: usize = 3;

fn day_groups() -> [(&'static str, Icon, &'static [Kind]); 6] {
    use Kind::*;
    [
        (t("Todos os dias", "Every day"), Icon::Days, &[]),
        (t("Corridas", "Races"), Icon::Race, &[Race]),
        (
            t("Missões e licenças", "Missions and licenses"),
            Icon::Mission,
            &[Mission, License],
        ),
        (
            t("Carros que chegaram", "Cars that came"),
            Icon::Bought,
            &[Prize, Bought],
        ),
        (t("Carros vendidos", "Cars sold"), Icon::Sold, &[Sold]),
        (
            t("Rodas e treinos", "Wheels and practice"),
            Icon::Practice,
            &[Part, Run],
        ),
    ]
}

fn in_group(day: &Day, kinds: &[Kind]) -> bool {
    kinds.is_empty() || kinds.contains(&day.kind)
}

struct Search {
    input: Entity<InputState>,
    _changes: Subscription,
}

/// The disc, read once for each ISO.
#[derive(Clone)]
struct Known(PathBuf, Arc<(Disc, World)>);

#[derive(Default)]
pub struct State {
    section: Section,
    /// The chosen group of each section.
    group: [usize; 3],
    only: Only,
    /// The event whose details show, by its group and place.
    open: Option<(usize, usize)>,
    career: Option<Result<Career, String>>,
    disc: Option<Known>,
    search: Option<Search>,
    /// The machine test that shows (the first with a car until one is chosen) and the car in it.
    test: Option<usize>,
    run: usize,
    /// The car under the mouse in the list, whose line stands out.
    over: Option<usize>,
    side: ScrollHandle,
    list: ScrollHandle,
}

pub fn on_enter(this: &mut Launcher, cx: &mut Context<Launcher>) {
    this.career.open = None;
    read(this, cx);
}

/// Reads the memory card again, and the disc the first time, on the background executor; the page keeps its place.
pub fn read(this: &mut Launcher, cx: &mut Context<Launcher>) {
    let files = this.backend.card_files();
    let known = this.career.disc.clone();
    let task = cx.background_executor().spawn(async move {
        let known = known.filter(|known| Some(&known.0) == files.iso.as_ref());
        load(&files, known)
    });
    cx.spawn(async move |this, cx| {
        let read = task.await;
        let _ = this.update(cx, |this, cx| {
            this.career.career = Some(read.map(|(career, disc)| {
                this.career.disc = Some(disc);
                career
            }));
            cx.notify();
        });
    })
    .detach();
}

fn load(files: &CardFiles, known: Option<Known>) -> Result<(Career, Known), String> {
    let iso = files.iso.clone().ok_or_else(|| {
        t(
            "Escolha o disco do jogo primeiro.",
            "Choose the game's disc first.",
        )
        .to_string()
    })?;
    let Some((_, save)) = files.read_gt4()? else {
        return Err(t(
            "Ainda não há um jogo salvo no memory card. Salve no GT4 e volte aqui.",
            "There is no saved game on the memory card yet. Save in GT4 and come back.",
        )
        .into());
    };
    let known = match known {
        Some(known) => known,
        None => {
            let world = crate::memcard::gt4::world::read(&iso)?;
            Known(iso, Arc::new((files.disc()?, world)))
        }
    };
    let (disc, world) = &*known.1;
    let runs = crate::speed_tests::read(&files.root);
    let options = RuleOptions {
        classics_1979: crate::options::classics_1979(&files.root),
        won_any_car: crate::options::won_any_car(&files.root)
            .then(|| crate::memcard::edits::first_places(&files.root, save.key())),
    };
    Ok((Career::new(&save, disc, world, &runs, &options), known))
}

/// The launcher's options that change what an event takes (#423).
#[derive(Default)]
struct RuleOptions {
    classics_1979: bool,
    /// With any car in a race already won: the races whose first place only the save editor gave.
    won_any_car: Option<HashSet<usize>>,
}

/// What an event asks now, and whether it asked for a car before and no longer does: the rules of its first race that
/// still has them.
fn rules_now(
    event: &Event,
    save: &Gt4Save,
    world: &World,
    options: &RuleOptions,
) -> Option<(Rules, bool)> {
    let open = |unit: usize| {
        options.won_any_car.as_ref().is_some_and(|edited| {
            event.championship.is_none()
                && save.won_on_card(unit)
                && save.won_for_its_car(unit)
                && !edited.contains(&unit)
        })
    };
    let first = *event.races.first()?;
    let unit = event.races.iter().copied().find(|&unit| !open(unit));
    let unit_shown = unit.unwrap_or(first);
    let mut rules = world.rules.get(unit_shown)?.clone();
    if options.classics_1979
        && let Some(race) = world.race_id(unit_shown)
    {
        rules.classics_to_1979(race);
    }
    let lifted = unit.is_none();
    if lifted {
        rules.any_car();
    }
    Some((rules, lifted))
}

impl Career {
    fn new(
        save: &Gt4Save,
        disc: &Disc,
        world: &World,
        runs: &Runs,
        options: &RuleOptions,
    ) -> Career {
        let garage = save.garage();
        let today = save.days() + 1;
        let units = disc.completion();
        let won = units.iter().filter(|&&unit| save.won_on_card(unit)).count();
        let names = race_names(disc);
        let diary = save.diary();
        Career {
            today,
            cars: car_lines(&garage, disc, world, today),
            events: event_groups(save, &garage, disc, world, options),
            complete: (won, units.len()),
            won: won_by_kind(save, disc),
            summary: Summary {
                lost_start: diary.first().is_some_and(|entry| entry.day > FIRST_DAY),
                totals: totals(save, &garage, &diary, disc, world),
                milestones: milestones(&diary, &disc.licenses, world, &names),
                tests: std::array::from_fn(|test| machine::runs(save, world, runs, test)),
            },
            days: diary
                .iter()
                .rev()
                .filter_map(|entry| day(entry, world, &names))
                .collect(),
        }
    }
}

/// The races won of each kind that "Complete" counts, each race once: together they are all the ones won.
fn won_by_kind(save: &Gt4Save, disc: &Disc) -> [usize; 4] {
    let units = |events: &[Vec<Event>]| -> Vec<usize> {
        let races = |e: &Event| -> Vec<usize> {
            let units = e.races.iter().chain(&e.championship);
            units.copied().collect()
        };
        events.iter().flatten().flat_map(races).collect()
    };
    let mut seen = HashSet::new();
    let kinds = [
        units(&disc.halls),
        units(&disc.makers),
        units(&disc.special),
        disc.missions.to_vec(),
    ];
    kinds.map(|units| {
        let new = units.into_iter().filter(|unit| seen.insert(*unit));
        new.filter(|&unit| save.won_on_card(unit)).count()
    })
}

/// Every car of the game with what the player has of it, or where it is to be got.
fn car_lines(garage: &[Owned], disc: &Disc, world: &World, today: u32) -> Vec<CarLine> {
    let prizes = prize_sources(disc);
    let mut have: HashMap<u32, (usize, u32)> = HashMap::new();
    for car in garage {
        let entry = have.entry(car.id).or_default();
        *entry = (entry.0 + 1, entry.1.max(car.meters));
    }
    let line = |car: &Car| {
        let (icon, detail, note) = match have.get(&car.id) {
            Some(&(count, meters)) => {
                let km = ui::thousands(meters as u64 / 1000);
                let detail = match count {
                    1 => t("Na garagem", "In the garage").to_string(),
                    _ => tr!("{count} na garagem", "{count} in the garage"),
                };
                (Icon::Car, detail, format!("{km} km"))
            }
            None => sources(car, &prizes, world, today),
        };
        CarLine {
            maker: car.maker,
            owned: have.contains_key(&car.id),
            lot: world
                .next_used(car.id, today)
                .is_some_and(|(day, _)| day == today),
            name: car.name.clone(),
            detail,
            note,
            icon,
        }
    };
    let mut lines: Vec<CarLine> = world.cars.iter().map(line).collect();
    lines.sort_by_key(|car| car.maker.to_lowercase());
    lines
}

/// Where a car comes from, a dealer, a prize and the next day of a used car lot, the ones there are: the easiest one's
/// icon, what they say and the dealer's price.
fn sources(
    car: &Car,
    prizes: &HashMap<u32, String>,
    world: &World,
    today: u32,
) -> (Icon, String, String) {
    let (mut icons, mut sources, mut price) = (Vec::new(), Vec::new(), String::new());
    if car.dealer && car.price > 0 {
        icons.push(Icon::Dealer);
        sources.push(t("Concessionária", "Dealer").to_string());
        price = format!("{} Cr.", ui::thousands(car.price as u64));
    }
    if let Some(prize) = prizes.get(&car.id) {
        icons.push(Icon::Prize);
        sources.push(prize.clone());
    }
    if let Some((day, _)) = world.next_used(car.id, today) {
        let used = match day - today {
            0 => t("Usado", "Used").to_string(),
            1 => t("Usado, amanhã", "Used, tomorrow").to_string(),
            days => tr!("Usado, em {days} dias", "Used, in {days} days"),
        };
        // On sale now comes before the others.
        let at = if day == today { 0 } else { icons.len() };
        icons.insert(at, Icon::Used);
        sources.insert(at, used);
    }
    let icon = icons.first().copied().unwrap_or(Icon::Car);
    (icon, sources.join(" · "), price)
}

/// What gives each prize car.
fn prize_sources(disc: &Disc) -> HashMap<u32, String> {
    let mut prizes = HashMap::new();
    let mut give = |id: Option<u32>, from: String| {
        if let Some(id) = id {
            prizes.entry(id).or_insert(from);
        }
    };
    for (group, events) in event_lists(disc) {
        for (name, event) in events {
            let from = match event.label.starts_with("rh_") {
                true => format!("{name}, {group}"),
                false => name,
            };
            give(event.prize, tr!("Prêmio: {}", "Prize: {}", from));
        }
    }
    for (set, id) in MISSION_SETS.iter().zip(disc.mission_prizes) {
        let (a, b) = (set.first, set.last);
        give(
            id,
            tr!("Prêmio: missões {a} a {b}", "Prize: missions {a} to {b}"),
        );
    }
    for license in &disc.licenses {
        let results = [
            t("todas as provas", "every test"),
            t("tudo em prata", "all silver"),
            t("tudo em ouro", "all gold"),
        ];
        let name = license_name(license.category);
        for (id, result) in license.prizes.into_iter().zip(results) {
            give(
                id,
                tr!("Prêmio: {name}, {result}", "Prize: {name}, {result}"),
            );
        }
    }
    for (id, percent) in disc.completion_prizes.into_iter().zip([25, 50, 100]) {
        give(
            id,
            tr!(
                "Prêmio: {percent}% do jogo",
                "Prize: {percent}% of the game"
            ),
        );
    }
    prizes
}

/// The Special Condition events' names on their page, by the course in their labels.
fn special_name(label: &str) -> &'static str {
    match label.trim_start_matches("rh_") {
        l if l.starts_with("assisi") => "Umbria",
        l if l.starts_with("capri") => "Capri",
        l if l.starts_with("grandcanyon") => "Grand Canyon",
        l if l.starts_with("icerace") => "Whistler",
        l if l.starts_with("nursnow") => "Chamonix",
        l if l.starts_with("paris_rally") => "George V",
        l if l.starts_with("smtsouth") => "Swiss Alps",
        l if l.starts_with("tahiti_maze") => "Tahiti",
        l if l.starts_with("tsukuba_wet") => "Tsukuba Wet",
        l if l.starts_with("yosemite_dirt_short") => "Yosemite II",
        _ => "Yosemite I",
    }
}

/// The events by group, with their names.
fn event_lists(disc: &Disc) -> Vec<(String, Vec<(String, &Event)>)> {
    let halls = HALLS.iter().zip(&disc.halls);
    let mut lists: Vec<(String, Vec<(String, &Event)>)> = halls
        .map(|(hall, events)| (hall, events, hall_name(hall.set).to_string()))
        .chain(MAKERS.iter().zip(&disc.makers).map(|(hall, events)| {
            let country = hall_name(hall.set);
            (
                hall,
                events,
                tr!("Montadoras: {country}", "Makers: {country}"),
            )
        }))
        .map(|(hall, events, name)| {
            let names = hall.events.iter().map(|listed| listed.name.to_string());
            (name, names.zip(events).collect())
        })
        .collect();
    for (level, events) in ["Easy", "Normal", "Hard"].into_iter().zip(&disc.special) {
        let named = |event: &'_ Event| special_name(&event.label).to_string();
        let name = format!("Special Condition {level}");
        lists.push((
            name,
            events.iter().map(|event| (named(event), event)).collect(),
        ));
    }
    lists
}

fn event_groups(
    save: &Gt4Save,
    garage: &[Owned],
    disc: &Disc,
    world: &World,
    options: &RuleOptions,
) -> Vec<EventGroup> {
    let car_name = |id: u32| world.car(id).map(|car| car.name.clone());
    let event = |(name, event): (String, &Event)| {
        let rules = rules_now(event, save, world, options);
        let won = save.event_won_on_card(event);
        let races = event.races.iter().filter(|&&unit| save.won_on_card(unit));
        let (mut chips, mut note) = (Vec::new(), String::new());
        if event.races.len() > 1 {
            let (races, total) = (races.count(), event.races.len());
            match event.championship {
                Some(_) => chips.push(tr!(
                    "Campeonato de {total} corridas",
                    "Championship of {total} races"
                )),
                None => {
                    note = tr!(
                        "{races} de {total} corridas vencidas",
                        "{races} of {total} races won"
                    );
                }
            }
        }
        if rules.as_ref().is_some_and(|(_, lifted)| *lifted) {
            chips.push(t("Qualquer carro (já vencida)", "Any car (already won)").to_string());
        }
        let rules = rules.map(|(rules, _)| rules);
        chips.extend(rules.iter().flat_map(rule_texts));
        let prize = event.prize.and_then(car_name);
        EventLine {
            won,
            name,
            detail: prize_text(prize.as_deref()),
            prize,
            medal: None,
            note,
            chips: chips.into_iter().map(|text| (text, None)).collect(),
            text: rules.map(|rules| entrants(&rules, garage, world)),
        }
    };
    let mut groups: Vec<EventGroup> = event_lists(disc)
        .into_iter()
        .map(|(name, events)| EventGroup {
            icon: match &events {
                events if events.iter().any(|(_, e)| e.label.starts_with("rh_")) => Icon::Special,
                _ if name.contains(':') => Icon::Dealer,
                _ => Icon::Race,
            },
            name,
            events: events.into_iter().map(event).collect(),
        })
        .collect();
    let missions = disc.missions.iter().enumerate().map(|(n, &unit)| {
        let set = MISSION_SETS.iter().zip(disc.mission_prizes);
        let set = set
            .clone()
            .find(|(set, _)| (set.first..=set.last).contains(&(n + 1)));
        let car = set.and_then(|(_, id)| id).and_then(car_name);
        EventLine {
            won: save.won_on_card(unit),
            name: tr!("Missão {}", "Mission {}", n + 1),
            detail: prize_text(car.as_deref()),
            prize: car,
            medal: None,
            note: String::new(),
            chips: Vec::new(),
            text: set.map(|(set, _)| {
                let (a, b) = (set.first, set.last);
                let text = tr!(
                    "O carro vem com o primeiro lugar nas missões {a} a {b}",
                    "The car comes with first place in missions {a} to {b}"
                );
                (text, String::new())
            }),
        }
    });
    groups.push(EventGroup {
        name: t("Missões", "Missions").into(),
        icon: Icon::Mission,
        events: missions.collect(),
    });
    for license in &disc.licenses {
        let tests = license.tests.iter().map(|test| {
            let medal = save.medal(test);
            let time = save.best_time(test).map(time_text);
            let medal_text = match medal {
                Medal::None => String::new(),
                medal => medal_name(medal).to_string(),
            };
            let note = [medal_text, time.unwrap_or_default()];
            let note: Vec<String> = note.into_iter().filter(|s| !s.is_empty()).collect();
            let chips = [Medal::Gold, Medal::Silver, Medal::Bronze]
                .into_iter()
                .zip(test.limits)
                .enumerate()
                .map(|(n, (medal, limit))| {
                    let text = format!("{} {}", medal_name(medal), time_text(limit));
                    (text, Some(n))
                });
            EventLine {
                won: medal != Medal::None,
                name: test_name(test),
                prize: None,
                medal: Some(medal),
                detail: note.join(" · "),
                note: String::new(),
                chips: chips.collect(),
                text: None,
            }
        });
        groups.push(EventGroup {
            name: license_name(license.category).into(),
            icon: Icon::License,
            events: tests.collect(),
        });
    }
    groups
}

fn prize_text(car: Option<&str>) -> String {
    car.map_or_else(String::new, |car| tr!("Prêmio: {car}", "Prize: {car}"))
}

/// An event's rules, a text each.
fn rule_texts(rules: &Rules) -> Vec<String> {
    let mut texts = Vec::new();
    let laps = rules.laps;
    match laps {
        0 => {}
        1 => texts.push(t("1 volta", "1 lap").into()),
        _ => texts.push(tr!("{laps} voltas", "{laps} laps")),
    }
    if let Some(license) = rules.license {
        let name = ["B", "A", "IB", "IA", "S"];
        let name = name.get(license as usize - 1).copied().unwrap_or("");
        texts.push(tr!("Licença {name}", "{name} license"));
    }
    match rules.years {
        (Some(from), Some(to)) => texts.push(tr!("De {from} a {to}", "From {from} to {to}")),
        (Some(from), None) => texts.push(tr!("De {from} em diante", "From {from} on")),
        (None, Some(to)) => texts.push(tr!("Até {to}", "Up to {to}")),
        (None, None) => {}
    }
    if let Some(country) = rules.country {
        let name = match country {
            1 => t("Carros do Japão", "Cars from Japan"),
            2 => t("Carros dos Estados Unidos", "Cars from the United States"),
            3 => t("Carros do Reino Unido", "Cars from the United Kingdom"),
            4 => t("Carros da Itália", "Cars from Italy"),
            5 => t("Carros da França", "Cars from France"),
            6 => t("Carros da Alemanha", "Cars from Germany"),
            _ => t("Carros da Europa", "Cars from Europe"),
        };
        texts.push(name.into());
    }
    if let Some(drive) = rules.drive {
        texts.push(tr!("Só {}", "{} only", drive.name()));
    }
    let aspiration = match rules.aspiration {
        Some(1) => Some(t("Sem turbo", "Naturally aspirated")),
        Some(2) => Some("Turbo"),
        Some(3) => Some(t("Compressor", "Supercharger")),
        _ => None,
    };
    texts.extend(aspiration.map(String::from));
    let kind = match rules.kind {
        Some(1) => Some(t("Carros de rua", "Road cars")),
        Some(2) => Some(t("Carros de corrida", "Race cars")),
        Some(3) => Some(t("Conversíveis", "Open cars")),
        _ => None,
    };
    texts.extend(kind.map(String::from));
    if let Some(ps) = rules.power {
        texts.push(tr!("{ps} PS ou mais", "{ps} PS or more"));
    }
    if let Some(kg) = rules.weight {
        let kg = ui::thousands(kg as u64);
        texts.push(tr!("Até {kg} kg", "Up to {kg} kg"));
    }
    if let Some(length) = rules.length {
        let mm = ui::thousands(length as u64);
        texts.push(tr!("Até {mm} mm", "Up to {mm} mm"));
    }
    if let Some(cars) = &rules.cars {
        let count = cars.len();
        texts.push(match count {
            1 => t("Um só modelo", "One model only").into(),
            _ => tr!("{count} modelos aceitos", "{count} models allowed"),
        });
    }
    texts
}

/// The cars of the garage that an event takes or, with none, some of the game's that it does: what it says and the names.
fn entrants(rules: &Rules, garage: &[Owned], world: &World) -> (String, String) {
    if rules.aspiration.is_some() {
        let text = t(
            "O save não diz quais carros da garagem têm turbo",
            "The save does not say which cars of the garage have a turbo",
        );
        return (text.into(), String::new());
    }
    let mut seen = HashSet::new();
    let can: Vec<&str> = garage
        .iter()
        .filter_map(|owned| Some((world.car(owned.id)?, owned)))
        .filter(|(car, owned)| rules.takes(car, owned) && seen.insert(car.id))
        .map(|(car, _)| car.name.as_str())
        .collect();
    if can.is_empty() {
        let models = world.cars.iter().filter(|car| rules.takes_model(car));
        let models = some_names(&models.map(|car| car.name.as_str()).collect::<Vec<_>>());
        let text = t(
            "Nenhum carro da garagem pode entrar. Modelos que servem:",
            "No car of the garage can enter. Models that fit:",
        );
        return (text.into(), models);
    }
    let text = match rules.power {
        Some(_) => t(
            "Podem entrar, pela potência no save, que pode ser antiga",
            "Can enter, by the power in the save, which may be old",
        ),
        None => t("Podem entrar", "Can enter"),
    };
    (text.into(), some_names(&can))
}

/// The names, or the first three and how many more.
fn some_names(names: &[&str]) -> String {
    if names.len() <= 4 {
        return names.join(", ");
    }
    let (first, more) = (names[..3].join(", "), names.len() - 3);
    tr!("{first} e mais {more}", "{first} and {more} more")
}

/// The name of each race, by its unit: the event's and, when it has more than one, the race's number.
fn race_names(disc: &Disc) -> HashMap<usize, String> {
    let mut names = HashMap::new();
    for (group, events) in event_lists(disc) {
        for (name, event) in events {
            let name = match event.label.starts_with("rh_") {
                true => format!("{name} ({})", group.rsplit(' ').next().unwrap_or("")),
                false => name,
            };
            names.extend(event.championship.map(|unit| (unit, name.clone())));
            for (n, &unit) in event.races.iter().enumerate() {
                let one = event.races.len() == 1;
                let race = n + 1;
                let text = match one {
                    true => name.clone(),
                    false => tr!("{name}, corrida {race}", "{name}, race {race}"),
                };
                names.insert(unit, text);
            }
        }
    }
    for (n, &unit) in disc.missions.iter().enumerate() {
        names.insert(unit, tr!("Missão {}", "Mission {}", n + 1));
    }
    for test in disc.licenses.iter().flat_map(|license| &license.tests) {
        names.insert(test.unit, test_name(test));
    }
    names
}

/// The summary's cards.
fn totals(
    save: &Gt4Save,
    garage: &[Owned],
    diary: &[Entry],
    disc: &Disc,
    world: &World,
) -> Vec<Total> {
    let totals = save.totals();
    let count = |n: usize| ui::thousands(n as u64);
    let plain = |text: String| vec![(None, text)];
    let models: HashSet<u32> = garage.iter().map(|car| car.id).collect();
    let (models, all) = (count(models.len()), count(world.cars.len()));
    let won = ui::thousands(totals.prize_money);
    let tests: Vec<Medal> = disc
        .licenses
        .iter()
        // The Coffee Breaks are not of a license: the game's Status page leaves them out too.
        .filter(|license| license.category != "l0c")
        .flat_map(|license| &license.tests)
        .map(|test| save.medal(test))
        .collect();
    let passed = tests.iter().filter(|medal| **medal != Medal::None).count();
    let medals =
        [(0, Medal::Gold), (1, Medal::Silver), (2, Medal::Bronze)].map(|(place, medal)| {
            let tests = tests.iter().filter(|m| **m == medal);
            (Some(place), count(tests.count()))
        });
    let times = |is: &dyn Fn(Happened) -> bool| count(diary.iter().filter(|e| is(e.what)).count());
    let bought = times(&|what| matches!(what, Happened::Got(_, 1 | 2)));
    let sold = times(&|what| matches!(what, Happened::Sold(..)));
    let driven = |meters: u64| {
        let km = ui::thousands(meters / 1000);
        plain(tr!("{km} km dirigidos", "{km} km driven"))
    };
    vec![
        Total {
            icon: Icon::Car,
            name: t("Garagem", "Garage"),
            number: count(garage.len()),
            unit: t("carros", "cars").into(),
            note: plain(tr!("{models} de {all} modelos", "{models} of {all} models")),
        },
        Total {
            icon: Icon::Money,
            name: t("Créditos", "Credits"),
            number: ui::thousands(save.credits()),
            unit: "Cr.".into(),
            note: plain(tr!("{won} Cr. em prêmios", "{won} Cr. in prizes")),
        },
        Total {
            icon: Icon::License,
            name: t("Licenças", "Licenses"),
            number: count(passed),
            unit: tr!("de {} testes", "of {} tests", count(tests.len())),
            note: medals.to_vec(),
        },
        Total {
            icon: Icon::Prize,
            name: t("Carros de prêmio", "Prize cars"),
            number: count(totals.prize_cars as usize),
            unit: String::new(),
            note: plain(tr!(
                "{bought} comprados · {sold} vendidos",
                "{bought} bought · {sold} sold"
            )),
        },
        Total {
            icon: Icon::Points,
            name: t("Pontos A-Spec", "A-Spec points"),
            number: ui::thousands(totals.points),
            unit: String::new(),
            note: driven(totals.meters.0),
        },
        Total {
            icon: Icon::Director,
            name: t("Nível B-Spec", "B-Spec skill level"),
            number: count(save.driver().level as usize),
            unit: tr!("de {}", "of {}", count(10_000)),
            note: driven(totals.meters.1),
        },
    ]
}

/// The numbers of wins and of cars that are a milestone, and the ones of days.
const ROUND: [usize; 7] = [10, 25, 50, 100, 250, 500, 1000];
const ROUND_DAYS: [u32; 5] = [100, 365, 500, 1000, 2000];

/// The career's milestones, the oldest first.
fn milestones(
    diary: &[Entry],
    licenses: &[License],
    world: &World,
    names: &HashMap<usize, String>,
) -> Vec<Milestone> {
    // The diary keeps the last 2,922 days: without the first ones nothing in it is known to be a first.
    if diary.first().is_none_or(|entry| entry.day > FIRST_DAY) {
        return Vec::new();
    }
    let mut found: Vec<Milestone> = Vec::new();
    let mut seen = HashSet::new();
    let (mut wins, mut cars) = (0, 0);
    // The tests of each license not passed yet.
    let units = |license: &License| license.tests.iter().map(|test| test.unit).collect();
    let mut left: Vec<HashSet<usize>> = licenses.iter().map(units).collect();
    for entry in diary {
        let day = career_day(entry.day);
        let mut add = |icon, what: String, name: &str| {
            found.push(Milestone {
                day,
                icon,
                what,
                name: name.to_string(),
            });
        };
        let race = |id| {
            let unit = world.unit(id);
            unit.and_then(|unit| names.get(&unit).cloned())
                .unwrap_or_default()
        };
        // Once each, by its Portuguese name.
        let mut first = |what: (&'static str, &'static str)| {
            seen.insert(what.0).then(|| t(what.0, what.1).to_string())
        };
        if ROUND_DAYS.contains(&day) {
            let days = ui::thousands(day as u64);
            let what = tr!("{days} dias de carreira", "{days} career days");
            add(Icon::Days, what, "");
        }
        match entry.what {
            Happened::Got(id, how) => {
                let name = world.car(id).map_or("", |car| &car.name);
                cars += 1;
                if let Some(what) = first(("Primeiro carro", "First car")) {
                    add(Icon::Bought, what, name);
                }
                if how == 4
                    && let Some(what) = first(("Primeiro carro de prêmio", "First prize car"))
                {
                    add(Icon::Prize, what, name);
                }
                if ROUND.contains(&cars) {
                    let count = ui::thousands(cars as u64);
                    let what = tr!("{count} carros conseguidos", "{count} cars got");
                    add(Icon::Car, what, name);
                }
            }
            Happened::Sold(id, _) => {
                let name = world.car(id).map_or("", |car| &car.name);
                if let Some(what) = first(("Primeiro carro vendido", "First car sold")) {
                    add(Icon::Sold, what, name);
                }
            }
            Happened::Race(id, place, _, championship) => {
                if place == 0 {
                    wins += 1;
                    if let Some(what) = first(("Primeira vitória", "First win")) {
                        add(Icon::Race, what, &race(id));
                    }
                    if ROUND.contains(&wins) {
                        let count = ui::thousands(wins as u64);
                        let what = tr!("{count} vitórias", "{count} wins");
                        add(Icon::Race, what, &race(id));
                    }
                }
                if championship
                    && let Some(what) =
                        first(("Primeiro campeonato vencido", "First championship won"))
                {
                    add(Icon::Trophy, what, &race(id));
                }
            }
            Happened::License(id, result, _) => {
                if result == 9
                    && let Some(what) = first(("Primeiro ouro em licença", "First license gold"))
                {
                    add(Icon::Points, what, &race(id));
                }
                let unit = world.unit(id).filter(|_| (9..13).contains(&result));
                for (license, left) in licenses.iter().zip(&mut left) {
                    if unit.is_some_and(|unit| left.remove(&unit)) && left.is_empty() {
                        let what = match license.category {
                            "l0c" => t("Todos os testes vencidos", "Every test won"),
                            _ => t("Licença completa", "License complete"),
                        };
                        add(
                            Icon::License,
                            what.to_string(),
                            license_name(license.category),
                        );
                    }
                }
            }
            Happened::Mission(id, 0, _) => {
                if let Some(what) = first(("Primeira missão vencida", "First mission won")) {
                    add(Icon::Mission, what, &race(id));
                }
            }
            Happened::Run(6) => {
                if let Some(what) = first(("Primeiro teste de velocidade", "First speed test")) {
                    add(Icon::Speed, what, "");
                }
            }
            _ => {}
        }
    }
    found
}

/// A day of the save as the career counts it, 1 the first one.
fn career_day(day: u32) -> u32 {
    day.saturating_sub(FIRST_DAY) + 1
}

/// What a day says; `None` for one with nothing in it.
fn day(entry: &Entry, world: &World, names: &HashMap<usize, String>) -> Option<Day> {
    let car = |id| {
        let unknown = || t("Um carro", "A car").to_string();
        world.car(id).map_or_else(unknown, |car| car.name.clone())
    };
    let race = |id| {
        let name = world.unit(id).and_then(|unit| names.get(&unit).cloned());
        name.unwrap_or_else(|| t("Corrida", "Race").into())
    };
    // The result is the place from 0, which the user asked not to show; past the sixth it did not finish.
    let finished = |result: u8, text: Option<String>| {
        let out = (result > 5).then(|| t("Não terminou", "Not finished").to_string());
        let texts: Vec<String> = out.into_iter().chain(text).collect();
        texts.join(" · ")
    };
    let (kind, name, detail) = match entry.what {
        Happened::Nothing => return None,
        Happened::Got(id, how) => {
            let (kind, how) = match how {
                1 => (Kind::Bought, t("Comprado", "Bought")),
                2 => (Kind::Bought, t("Comprado usado", "Bought used")),
                3 => (Kind::Bought, t("Recebido em troca", "Got in a trade")),
                _ => (Kind::Prize, t("Prêmio", "Prize")),
            };
            (kind, car(id), how.to_string())
        }
        Happened::Sold(id, price) => {
            // The diary keeps no price above this one.
            let more = if price == u16::MAX { "+" } else { "" };
            let price = ui::thousands(price as u64);
            let detail = tr!(
                "Vendido por {price}{more} Cr.",
                "Sold for {price}{more} Cr."
            );
            (Kind::Sold, car(id), detail)
        }
        Happened::Race(id, result, best, _) => {
            let lap = best.map(time_text);
            let lap = lap.map(|lap| tr!("Melhor volta {lap}", "Best lap {lap}"));
            (Kind::Race, race(id), finished(result, lap))
        }
        Happened::Mission(id, result, time) => {
            let detail = finished(result, time.map(time_text));
            (Kind::Mission, race(id), detail)
        }
        Happened::License(id, _, time) => {
            let texts = [
                Some(t("Licença", "License").to_string()),
                time.map(time_text),
            ];
            let texts: Vec<String> = texts.into_iter().flatten().collect();
            (Kind::License, race(id), texts.join(" · "))
        }
        Happened::Part => {
            let name = t("Rodas ou aerofólio", "Wheels or a wing").to_string();
            (Kind::Part, name, String::new())
        }
        Happened::Run(what) => {
            let name = match what {
                5 => "Photo Travel",
                6 => t("Teste de máquina", "Machine test"),
                _ => t("Treino livre", "Practice"),
            };
            (Kind::Run, name.to_string(), String::new())
        }
    };
    Some(Day {
        number: career_day(entry.day),
        kind,
        name,
        detail,
    })
}

/// `1'23.456`.
fn time_text(ms: u32) -> String {
    format!("{}'{:02}.{:03}", ms / 60_000, ms / 1000 % 60, ms % 1000)
}

/// `Dia 695` / `Day 695`.
fn day_text(day: u32) -> String {
    let number = ui::thousands(day as u64);
    tr!("Dia {number}", "Day {number}")
}

/// A text as the search compares it: small letters, none of the marks between words.
fn plain(text: &str) -> String {
    let kept = text.chars().filter(|c| c.is_alphanumeric());
    kept.flat_map(char::to_lowercase).collect()
}

/// The way back to Home and the sections, on the traffic lights' line, which macOS hides in `fullscreen`.
pub fn toolbar(p: &Palette, fullscreen: bool, cx: &mut Context<Launcher>) -> Vec<AnyElement> {
    super::achievements::toolbar(p, fullscreen, cx)
}

pub fn page(
    this: &mut Launcher,
    p: &Palette,
    banners: Vec<Stateful<gpui::Div>>,
    window: &mut Window,
    cx: &mut Context<Launcher>,
) -> AnyElement {
    if this.career.search.is_none() {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(t("Buscar", "Search")));
        let changes = cx.subscribe_in(&input, window, |this, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.career.list.set_offset(point(px(0.), px(0.)));
                cx.notify();
            }
        });
        this.career.search = Some(Search {
            input,
            _changes: changes,
        });
    }
    let state = &this.career;
    let typed = state.search.as_ref().unwrap().input.read(cx).value();
    let view = window.viewport_size();
    let (view_w, view_h) = (f32::from(view.width), f32::from(view.height));
    let page_w = (view_w * 0.82).clamp(1060., 1400.).min(view_w);
    let narrow = page_w < NARROW;
    let side_w = if narrow { SIDE_W.1 } else { SIDE_W.0 };
    let career = match &state.career {
        Some(Ok(career)) => Some(career),
        _ => None,
    };
    let body = match &state.career {
        Some(Ok(career)) => div()
            .flex()
            .flex_row()
            .flex_1()
            .min_h_0()
            .pt(px(18.))
            .gap(px(28.))
            .child(side(state, career, side_w, p, cx))
            .child(lines(state, career, &typed, (view_h, narrow), p, cx)),
        Some(Err(error)) => div().flex_1().child(empty(Icon::Summary, error, "", p)),
        None => div(),
    };
    any(div()
        .relative()
        .size_full()
        .child(circuit(state.section))
        .child(
            div()
                .relative()
                .flex()
                .flex_col()
                .size_full()
                .max_w(px(page_w))
                .mx_auto()
                .px(px(28.))
                .child(top(state.section, career, side_w, narrow, p, cx))
                .when(!banners.is_empty(), |page| {
                    page.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .pt(px(12.))
                            .children(banners),
                    )
                })
                .child(body),
        ))
}

/// The section's circuit, a wireframe at the top right, behind the page.
fn circuit(section: Section) -> gpui::Div {
    let tall = 212.;
    // In the middle of the top.
    let top = (TOP_H - tall) / 2.;
    div().absolute().top(px(top)).right(px(18.)).child(
        img(crate::art::circuit(section as usize))
            .w(px(tall * crate::art::CIRCUIT_ASPECT))
            .h(px(tall))
            .opacity(0.8)
            .object_fit(ObjectFit::Contain),
    )
}

/// The sections and the chosen one's number.
fn top(
    section: Section,
    career: Option<&Career>,
    side_w: f32,
    narrow: bool,
    p: &Palette,
    cx: &mut Context<Launcher>,
) -> gpui::Div {
    let number = career.map(|career| {
        let (number, caption) = number(section, career);
        let size = if narrow { 64. } else { 84. };
        div()
            .absolute()
            // From the top, so it stays in place from a section to another.
            .top(px(NUMBER_Y))
            // In line with the text under it: a digit has a space before it.
            .left(px(ROW_X))
            .w(px(side_w - 2. * ROW_X))
            .flex()
            .flex_col()
            .child(
                div()
                    .ml(px(-size * 0.04))
                    .text_size(px(size))
                    .line_height(px(size * 0.94))
                    .font_weight(FontWeight::SEMIBOLD)
                    .whitespace_nowrap()
                    .child(number),
            )
            .child(muted(p, caption).text_size(px(14.)).line_height(px(20.)))
    });
    div()
        .relative()
        .flex_none()
        .w_full()
        .h(px(TOP_H))
        .child(
            div()
                .absolute()
                .top(px(BAR_H))
                .left_0()
                .child(sections(section, p, cx)),
        )
        .children(number)
}

/// A section's number and what it counts.
fn number(section: Section, career: &Career) -> (String, String) {
    match section {
        Section::Cars => {
            let have = career.cars.iter().filter(|c| c.owned).count();
            let all = career.cars.len();
            (have.to_string(), tr!("de {all} carros", "of {all} cars"))
        }
        Section::Events => {
            // Cut to one decimal, as the game does.
            let (won, all) = career.complete;
            let tenths = won * 1000 / all.max(1);
            let mark = if prep::i18n::en() { '.' } else { ',' };
            let number = match tenths {
                1000 => "100%".to_string(),
                _ => format!("{}{mark}{}%", tenths / 10, tenths % 10),
            };
            (number, t("do jogo", "of the game").to_string())
        }
        Section::Diary => (
            ui::thousands(career.today as u64),
            t("dias de carreira", "career days").to_string(),
        ),
    }
}

/// The sections as tabs in one white bar, the open one on ink as in Settings.
fn sections(section: Section, p: &Palette, cx: &mut Context<Launcher>) -> gpui::Div {
    let tabs = [
        (Section::Cars, "career-cars", Icon::Car, t("Carros", "Cars")),
        (
            Section::Events,
            "career-events",
            Icon::Trophy,
            t("Eventos", "Events"),
        ),
        (
            Section::Diary,
            "career-diary",
            Icon::Summary,
            t("Diário", "Diary"),
        ),
    ];
    div()
        .flex()
        .flex_row()
        .gap(px(2.))
        .p(px(4.))
        .rounded(px(999.))
        .bg(p.panel)
        .children(tabs.map(|(to, id, icon, name)| {
            let on = to == section;
            let hover = p.panel_2;
            let shade = if on { Shade::White } else { Shade::Muted };
            let tab = div()
                .id(id)
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .h(px(36.))
                .px(px(16.))
                .rounded(px(999.))
                .cursor_pointer()
                .text_size(px(15.))
                .font_weight(FontWeight::MEDIUM)
                .map(|tab| match on {
                    true => tab.bg(p.ink).text_color(gpui::white()),
                    false => tab.text_color(p.muted).hover(move |style| style.bg(hover)),
                })
                .child(img(crate::art::icon(icon, shade)).flex_none().size(px(17.)))
                .child(name)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let state = &mut this.career;
                    (state.section, state.only, state.open) = (to, Only::All, None);
                    state.side.set_offset(point(px(0.), px(0.)));
                    state.list.set_offset(point(px(0.), px(0.)));
                    cx.notify();
                }));
            // The open tab keeps its ink under the controller.
            let tint = if on { p.ink.opacity(0.8) } else { p.panel_2 };
            ui::pad_focus(tab, tint)
        }))
}

/// A scrolling column whose scroll follows the controller's focus.
fn scrolling(
    id: &'static str,
    scroll: &ScrollHandle,
    children: Vec<AnyElement>,
) -> Stateful<gpui::Div> {
    let follow = scroll.clone();
    div()
        .id(id)
        .size_full()
        .overflow_y_scroll()
        .track_scroll(scroll)
        .child(
            div()
                .flex()
                .flex_col()
                .w_full()
                .pb(px(32.))
                .children(children)
                .child(
                    canvas(
                        move |_, window, _| crate::pad::follow(&follow, window),
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .size_0(),
                ),
        )
}

/// The rows of a long list, `count` of [`ROW_H`]: only the ones in view and [`SPARE`] around them are made, and the space
/// of the others is kept. A full diary has 2,922.
fn in_view(
    scroll: &ScrollHandle,
    view_h: f32,
    count: usize,
    mut row: impl FnMut(usize) -> AnyElement,
) -> Vec<AnyElement> {
    let drawn = drawn(-f32::from(scroll.offset().y), view_h, count);
    let space = |rows: usize| any(div().flex_none().h(px(rows as f32 * ROW_H)));
    let after = space(count - drawn.end);
    let mut rows = vec![space(drawn.start)];
    rows.extend(drawn.map(&mut row));
    rows.push(after);
    rows
}

/// Which of `count` rows are made with the list scrolled by `down`.
fn drawn(down: f32, view_h: f32, count: usize) -> std::ops::Range<usize> {
    let first = (down.max(0.) / ROW_H) as usize;
    let shown = (view_h / ROW_H).ceil() as usize + 1;
    let end = (first + shown + SPARE).min(count);
    // A list that got shorter is still scrolled past its end in its first frame.
    let start = first.saturating_sub(SPARE).min(end.saturating_sub(shown));
    start..end
}

/// The square at the start of a line: `icon` on `back`.
fn tile(icon: Icon, shade: Shade, back: Hsla) -> gpui::Div {
    div()
        .flex_none()
        .size(px(36.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(10.))
        .bg(back)
        .child(img(crate::art::icon(icon, shade)).size(px(18.)))
}

/// A line's content: its tile, its name over a detail in gray, and what goes at the right.
fn content(
    tile: gpui::Div,
    name: &str,
    detail: &str,
    strong: bool,
    right: Vec<AnyElement>,
    p: &Palette,
) -> gpui::Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(14.))
        .h(px(ROW_H))
        .child(tile)
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(px(1.))
                .child(
                    div()
                        .truncate()
                        .text_size(px(15.))
                        .line_height(px(20.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if strong { p.text } else { p.muted })
                        .child(name.to_string()),
                )
                .when(!detail.is_empty(), |text| {
                    text.child(small(p, detail.to_string()).truncate().line_height(px(16.)))
                }),
        )
        .children(right)
}

/// A line of a list, white under the mouse and the controller; a tab stop, so the controller can scroll the list.
fn row(id: String, content: gpui::Div, p: &Palette, cx: &mut Context<Launcher>) -> AnyElement {
    let white = p.panel;
    let row = div()
        .id(SharedString::from(id.clone()))
        .px(px(ROW_X))
        .rounded(px(12.))
        .hover(move |style| style.bg(white))
        .child(content);
    any(crate::pad::reveal(id, ui::pad_focus(row, p.panel), cx))
}

fn dot(color: Hsla) -> gpui::Div {
    div().flex_none().size(px(8.)).rounded(px(999.)).bg(color)
}

/// What a list with nothing in it shows: why, and what fills it.
fn empty(icon: Icon, title: &str, text: &str, p: &Palette) -> AnyElement {
    any(div()
        .flex()
        .flex_col()
        .items_center()
        .pt(px(64.))
        .px(px(24.))
        .text_center()
        .child(
            div()
                .size(px(64.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(18.))
                .bg(p.line)
                .child(img(crate::art::icon(icon, Shade::Muted)).size(px(28.))),
        )
        .child(
            div()
                .mt(px(16.))
                .text_size(px(15.))
                .font_weight(FontWeight::MEDIUM)
                .child(title.to_string()),
        )
        .when(!text.is_empty(), |empty| {
            empty.child(
                muted(p, text.to_string())
                    .mt(px(4.))
                    .max_w(px(380.))
                    .text_size(px(13.)),
            )
        }))
}

/// The left column: the section's groups, each with its count.
fn side(
    state: &State,
    career: &Career,
    width: f32,
    p: &Palette,
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let chosen = state.group[state.section as usize];
    let white = p.panel;
    let rows = groups(state.section, career)
        .into_iter()
        .enumerate()
        .map(|(n, group)| {
            let id = format!("career-group-{n}");
            let shade = if n == chosen {
                Shade::Ink
            } else {
                Shade::Muted
            };
            let row = div()
                .id(SharedString::from(id.clone()))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(12.))
                .h(px(38.))
                .px(px(ROW_X))
                .rounded(px(10.))
                .cursor_pointer()
                .when(n == chosen, |row| row.bg(p.panel))
                .hover(move |style| style.bg(white))
                .child(
                    img(crate::art::icon(group.icon, shade))
                        .flex_none()
                        .size(px(16.)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(14.))
                        .when(n == chosen, |name| name.font_weight(FontWeight::MEDIUM))
                        .child(group.name),
                )
                .child(
                    small(p, group.count)
                        .flex_none()
                        .when(group.whole, |count| count.text_color(p.text)),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    let state = &mut this.career;
                    state.group[state.section as usize] = n;
                    state.open = None;
                    state.list.set_offset(point(px(0.), px(0.)));
                    // A group chosen leaves the search.
                    let input = state.search.as_ref().map(|search| search.input.clone());
                    if let Some(input) = input {
                        input.update(cx, |input, cx| input.set_value("", window, cx));
                    }
                    cx.notify();
                }));
            any(crate::pad::reveal(id, ui::pad_focus(row, p.panel), cx))
        })
        .collect();
    any(div()
        .flex_none()
        .w(px(width))
        .h_full()
        .child(scrolling("career-side", &state.side, rows)))
}

/// The makers in the order of the cars' lines.
fn makers(career: &Career) -> Vec<&'static str> {
    let mut makers: Vec<_> = career.cars.iter().map(|car| car.maker).collect();
    makers.dedup();
    makers
}

struct Group {
    name: String,
    icon: Icon,
    count: String,
    /// Nothing of it is missing.
    whole: bool,
}

impl Group {
    fn of(name: String, icon: Icon, done: usize, all: usize) -> Group {
        Group {
            name,
            icon,
            count: format!("{done}/{all}"),
            whole: done == all,
        }
    }
}

fn groups(section: Section, career: &Career) -> Vec<Group> {
    match section {
        Section::Cars => {
            let group = |name: &str, icon, cars: Vec<&CarLine>| {
                let owned = cars.iter().filter(|car| car.owned).count();
                Group::of(name.to_string(), icon, owned, cars.len())
            };
            let lots = career.cars.iter().filter(|car| car.lot).collect();
            let name = t("Usados desta semana", "Used cars this week");
            let lots = group(name, Icon::Used, lots);
            let makers = makers(career).into_iter().map(|maker| {
                let cars = career.cars.iter().filter(|car| car.maker == maker);
                group(maker, Icon::Car, cars.collect())
            });
            std::iter::once(lots).chain(makers).collect()
        }
        Section::Events => {
            let group = |group: &EventGroup| {
                let won = group.events.iter().filter(|event| event.won).count();
                Group::of(group.name.clone(), group.icon, won, group.events.len())
            };
            career.events.iter().map(group).collect()
        }
        Section::Diary => {
            let summary = Group {
                name: t("Resumo", "Summary").to_string(),
                icon: Icon::Summary,
                count: String::new(),
                whole: false,
            };
            let milestones = Group {
                name: t("Marcos", "Milestones").to_string(),
                icon: Icon::Points,
                count: ui::thousands(career.summary.milestones.len() as u64),
                whole: false,
            };
            let runs: usize = career.summary.tests.iter().map(Vec::len).sum();
            let tests = Group {
                name: t("Testes de velocidade", "Speed tests").to_string(),
                icon: Icon::Speed,
                count: ui::thousands(runs as u64),
                whole: false,
            };
            let days = day_groups().map(|(name, icon, kinds)| {
                let days = career.days.iter().filter(|day| in_group(day, kinds));
                Group {
                    name: name.to_string(),
                    icon,
                    count: ui::thousands(days.count() as u64),
                    whole: false,
                }
            });
            [summary, milestones, tests]
                .into_iter()
                .chain(days)
                .collect()
        }
    }
}

/// The right column: the filter, the search and the lines of the chosen group, or of what is searched.
fn lines(
    state: &State,
    career: &Career,
    typed: &str,
    (view_h, narrow): (f32, bool),
    p: &Palette,
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let sought = plain(typed);
    let rows = match state.section {
        Section::Cars => car_rows(state, career, &sought, view_h, p, cx),
        Section::Events => event_rows(state, career, &sought, p, cx),
        Section::Diary if sought.is_empty() && state.group[2] < DAYS => match state.group[2] {
            MILESTONES => milestone_rows(&career.summary, p, cx),
            TESTS => machine::panels(state, &career.summary.tests, narrow, p, cx),
            _ => summary_panels(career, narrow, p, cx),
        },
        Section::Diary => day_rows(state, career, &sought, view_h, p, cx),
    };
    let rows = match (rows.is_empty(), sought.is_empty()) {
        (false, _) => rows,
        (true, false) => {
            let title = tr!("Nada com \"{typed}\"", "Nothing with \"{typed}\"");
            vec![empty(Icon::Search, &title, "", p)]
        }
        (true, true) => {
            let (icon, title, text) = nothing(state);
            vec![empty(icon, title, text, p)]
        }
    };
    let search = &state.search.as_ref().unwrap().input;
    let field = Styled::h(Input::new(search).focus_ring(false), px(34.))
        .bg(p.panel)
        .rounded(px(9.))
        .text_size(px(14.));
    any(div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .h_full()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(12.))
                .pb(px(12.))
                .child(match state.section {
                    Section::Diary => title(state, &sought),
                    _ => filter(state, p, cx),
                })
                .child(
                    div()
                        .w(px(220.))
                        .flex_shrink(1.)
                        .min_w(px(110.))
                        .child(field),
                ),
        )
        .child(
            div()
                .flex_1()
                .min_h_0()
                .child(scrolling("career-list", &state.list, rows)),
        ))
}

/// The diary's list has no filter: its groups are one. The chosen group's name is in its place.
fn title(state: &State, sought: &str) -> gpui::Div {
    let name = match state.group[2].checked_sub(DAYS) {
        _ if !sought.is_empty() => t("Todos os dias", "Every day"),
        Some(group) => day_groups()[group].0,
        None => match state.group[2] {
            MILESTONES => t("Marcos", "Milestones"),
            TESTS => t("Testes de velocidade", "Speed tests"),
            _ => t("Resumo", "Summary"),
        },
    };
    div()
        .px(px(ROW_X))
        .min_w_0()
        .truncate()
        .text_size(px(20.))
        .font_weight(FontWeight::LIGHT)
        .child(name)
}

/// Why the chosen group has no line: an icon, what it is and what would fill it.
fn nothing(state: &State) -> (Icon, &'static str, &'static str) {
    let save = t(
        "Jogue, salve no GT4 e volte aqui.",
        "Play, save in GT4 and come back.",
    );
    match (state.section, state.only) {
        (Section::Cars, Only::Left) => (
            Icon::Check,
            t("Você tem todos estes carros", "You have all of these cars"),
            "",
        ),
        (Section::Cars, Only::Done) => (
            Icon::Car,
            t(
                "Nenhum destes carros está na garagem",
                "None of these cars is in the garage",
            ),
            t(
                "Em Faltam, cada um diz onde conseguir.",
                "Under Missing, each one says where to get it.",
            ),
        ),
        (Section::Cars, Only::All) => (
            Icon::Used,
            t("Nenhum usado esta semana", "No used cars this week"),
            "",
        ),
        (Section::Events, Only::Left) => (
            Icon::Trophy,
            t("Tudo vencido aqui", "Everything here is won"),
            "",
        ),
        (Section::Events, _) => (
            Icon::Trophy,
            t("Nada vencido aqui ainda", "Nothing won here yet"),
            "",
        ),
        (Section::Diary, _)
            if state.group[2] == MILESTONES
                && matches!(&state.career, Some(Ok(career)) if career.summary.lost_start) =>
        {
            (
                Icon::Points,
                t("Sem marcos neste save", "No milestones in this save"),
                t(
                    "O diário do jogo guarda só os últimos 2.922 dias, e sem os primeiros não se sabe o que veio antes.",
                    "The game's diary keeps only the last 2,922 days, and without the first ones nothing is known to be a first.",
                ),
            )
        }
        (Section::Diary, _) => {
            let (_, icon, _) = day_groups()[state.group[2].saturating_sub(DAYS)];
            let title = match icon {
                Icon::Race => t("Nenhuma corrida no diário", "No races in the diary"),
                Icon::Mission => t(
                    "Nenhuma missão ou licença no diário",
                    "No missions or licenses in the diary",
                ),
                Icon::Sold => t("Nenhum carro vendido", "No cars sold"),
                Icon::Bought => t("Nenhum carro no diário", "No cars in the diary"),
                _ => t("Nada no diário", "Nothing in the diary"),
            };
            (icon, title, save)
        }
    }
}

fn car_rows(
    state: &State,
    career: &Career,
    sought: &str,
    view_h: f32,
    p: &Palette,
    cx: &mut Context<Launcher>,
) -> Vec<AnyElement> {
    // The first group is the lots'.
    let maker = state.group[0].checked_sub(1).map(|n| makers(career)[n]);
    let of = career.cars.iter().filter(|car| match sought {
        "" => maker.map_or(car.lot, |maker| car.maker == maker),
        _ => plain(&car.name).contains(sought),
    });
    let cars: Vec<&CarLine> = of.filter(|car| shows(state.only, car.owned)).collect();
    if cars.is_empty() {
        return Vec::new();
    }
    in_view(&state.list, view_h, cars.len(), |n| {
        let car = cars[n];
        let tile = match car.owned {
            true => tile(Icon::Car, Shade::White, p.ink),
            false => tile(car.icon, Shade::Muted, p.line),
        };
        let now = (car.lot && !car.owned).then(|| {
            any(div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(12.))
                .child(dot(p.ok))
                .child(t("À venda agora", "On sale now")))
        });
        let note = (!car.note.is_empty()).then(|| {
            any(small(p, car.note.clone())
                .flex_none()
                .when(car.owned, |note| note.text_color(p.text)))
        });
        let right = now.into_iter().chain(note).collect();
        let content = content(tile, &car.name, &car.detail, car.owned, right, p);
        row(format!("career-car-{n}"), content, p, cx)
    })
}

fn day_rows(
    state: &State,
    career: &Career,
    sought: &str,
    view_h: f32,
    p: &Palette,
    cx: &mut Context<Launcher>,
) -> Vec<AnyElement> {
    let kinds = match sought {
        "" => day_groups()[state.group[2] - DAYS].2,
        _ => &[],
    };
    let found = |day: &&Day| {
        sought.is_empty()
            || plain(&day.name).contains(sought)
            || plain(&day.detail).contains(sought)
    };
    let of = career.days.iter().filter(|day| in_group(day, kinds));
    let days: Vec<&Day> = of.filter(found).collect();
    if days.is_empty() {
        return Vec::new();
    }
    in_view(&state.list, view_h, days.len(), |n| {
        let day = days[n];
        let number = any(small(p, day_text(day.number)).flex_none());
        let tile = tile(day.kind.icon(), Shade::Ink, p.line);
        let content = content(tile, &day.name, &day.detail, true, vec![number], p);
        row(format!("career-day-{n}"), content, p, cx)
    })
}

/// A white panel of the summary; a tab stop, so the controller can scroll to it.
fn panel(
    id: &'static str,
    children: Vec<AnyElement>,
    p: &Palette,
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let panel = div()
        .id(id)
        .mb(px(14.))
        .flex()
        .flex_col()
        .rounded(px(14.))
        .bg(p.panel)
        .children(children);
    any(crate::pad::reveal(id, ui::pad_focus(panel, p.panel_2), cx))
}

/// The diary's summary: the races won, the largest of it, in one bar by kind, and a card for each total.
fn summary_panels(
    career: &Career,
    narrow: bool,
    p: &Palette,
    cx: &mut Context<Launcher>,
) -> Vec<AnyElement> {
    let cards = career.summary.totals.iter().enumerate().map(|(n, total)| {
        let note = total.note.iter().map(|(medal, text)| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.))
                .children(medal.map(|medal| dot(p.medals[medal])))
                .child(small(p, text.clone()))
        });
        let card = div()
            .id(("career-total", n))
            .flex()
            .flex_col()
            .rounded(px(14.))
            .bg(p.panel)
            .px(px(18.))
            .pt(px(16.))
            .pb(px(18.))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        img(crate::art::icon(total.icon, Shade::Muted))
                            .flex_none()
                            .size(px(16.)),
                    )
                    .child(small(p, total.name)),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_baseline()
                    .gap(px(6.))
                    .pt(px(18.))
                    .child(
                        div()
                            .text_size(px(26.))
                            .line_height(px(30.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(total.number.clone()),
                    )
                    .child(small(p, total.unit.clone())),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(14.))
                    .pt(px(4.))
                    .children(note),
            );
        let card = ui::pad_focus(card, p.panel_2);
        crate::pad::reveal(format!("career-total-{n}"), card, cx)
    });
    let cards: Vec<_> = cards.collect();
    vec![
        panel("career-progress-panel", vec![progress(career, p)], p, cx),
        any(div()
            .grid()
            .grid_cols(if narrow { 2 } else { 3 })
            .gap(px(14.))
            .pb(px(14.))
            .children(cards)),
    ]
}

/// The milestones on lines like the days', the oldest first.
fn milestone_rows(summary: &Summary, p: &Palette, cx: &mut Context<Launcher>) -> Vec<AnyElement> {
    let rows = summary.milestones.iter().enumerate().map(|(n, found)| {
        let day = any(small(p, day_text(found.day)).flex_none());
        let tile = tile(found.icon, Shade::Ink, p.line);
        let line = content(tile, &found.what, &found.name, true, vec![day], p);
        row(format!("milestone-{n}"), line, p, cx)
    });
    rows.collect()
}

/// The races won of the ones "Complete" counts, as one bar: a part for each kind, and what is left in gray.
fn progress(career: &Career, p: &Palette) -> AnyElement {
    let (won, all) = career.complete;
    let count = |n: usize| ui::thousands(n as u64);
    let names = [
        t("Eventos", "Events"),
        t("Montadoras", "Makers"),
        "Special Condition",
        t("Missões", "Missions"),
    ];
    let parts = names.into_iter().zip(career.won).zip(p.parts);
    let left = ((t("Faltam", "Left"), all - won), p.line);
    let parts = parts.chain([left]).filter(|((_, n), _)| *n > 0);
    let parts = parts.map(|((name, n), color)| ui::Part {
        name: name.into(),
        amount: n as u64,
        text: count(n),
        color,
    });
    let of = count(all);
    any(div()
        .flex()
        .flex_col()
        .px(px(24.))
        .pt(px(22.))
        .pb(px(24.))
        .child(
            div()
                .flex()
                .flex_row()
                .items_baseline()
                .gap(px(10.))
                .child(
                    div()
                        .text_size(px(52.))
                        .line_height(px(56.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(count(won)),
                )
                .child(
                    muted(p, tr!("de {of} corridas vencidas", "of {of} races won"))
                        .text_size(px(15.)),
                ),
        )
        .child(ui::parts_bar(p, "career-progress", parts.collect()).mt(px(18.))))
}

/// Whether a line that is `done` (owned, won) shows.
fn shows(only: Only, done: bool) -> bool {
    match only {
        Only::All => true,
        Only::Left => !done,
        Only::Done => done,
    }
}

/// A round button of a choice; the chosen one is over `fill`.
fn chip(name: &'static str, on: bool, fill: Hsla, p: &Palette) -> Stateful<gpui::Div> {
    let text = p.text;
    div()
        .id(name)
        .px(px(10.))
        .h(px(28.))
        .flex()
        .items_center()
        .rounded(px(999.))
        .cursor_pointer()
        .text_size(px(13.))
        .text_color(if on { p.text } else { p.muted })
        .when(on, |chip| chip.bg(fill))
        .hover(move |style| style.text_color(text))
        .child(name)
}

fn filter(state: &State, p: &Palette, cx: &mut Context<Launcher>) -> gpui::Div {
    let names = match state.section {
        Section::Cars => [
            t("Todos", "All"),
            t("Faltam", "Missing"),
            t("Tenho", "Owned"),
        ],
        _ => [t("Todos", "All"), t("Faltam", "Left"), t("Vencidos", "Won")],
    };
    let chips = [Only::All, Only::Left, Only::Done].into_iter().zip(names);
    div()
        .flex()
        .flex_row()
        .flex_none()
        .gap(px(6.))
        .px(px(ROW_X - 10.))
        .children(chips.map(|(only, name)| {
            let chip = chip(name, only == state.only, p.panel, p).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.career.only = only;
                    this.career.open = None;
                    this.career.list.set_offset(point(px(0.), px(0.)));
                    cx.notify();
                },
            ));
            ui::pad_focus(chip, p.panel)
        }))
}

fn event_rows(
    state: &State,
    career: &Career,
    sought: &str,
    p: &Palette,
    cx: &mut Context<Launcher>,
) -> Vec<AnyElement> {
    let mut rows = Vec::new();
    let mut total = 0;
    for (g, group) in career.events.iter().enumerate() {
        for (n, event) in group.events.iter().enumerate() {
            let prize = event.prize.as_deref().unwrap_or("");
            let wanted = match sought {
                "" => g == state.group[1],
                _ => plain(&event.name).contains(sought) || plain(prize).contains(sought),
            };
            if !wanted || !shows(state.only, event.won) {
                continue;
            }
            total += 1;
            if total <= FOUND || sought.is_empty() {
                let open = state.open == Some((g, n));
                rows.push(event_row((g, n), event, open, p, cx));
            }
        }
    }
    if !sought.is_empty() && total > FOUND {
        let more = total - FOUND;
        rows.push(any(small(p, tr!("e mais {more}", "and {more} more"))
            .px(px(ROW_X))
            .py(px(10.))));
    }
    rows
}

/// An event's line; open, its prize car, its rules and who can enter are under it.
fn event_row(
    at: (usize, usize),
    event: &EventLine,
    open: bool,
    p: &Palette,
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let id = format!("career-event-{}-{}", at.0, at.1);
    let icon = if event.medal.is_some() {
        Icon::License
    } else {
        Icon::Trophy
    };
    let metal = match event.medal {
        Some(Medal::Gold) => Some(p.medals[0]),
        Some(Medal::Silver) => Some(p.medals[1]),
        Some(Medal::Bronze) => Some(p.medals[2]),
        _ => None,
    };
    let tile = match (metal, event.won) {
        (Some(metal), _) => tile(icon, Shade::Ink, metal),
        (None, true) => tile(icon, Shade::White, p.ink),
        (None, false) => tile(icon, Shade::Muted, p.line),
    };
    let chevron = if open { Icon::Open } else { Icon::Closed };
    let right = vec![
        any(small(p, event.note.clone()).flex_none()),
        any(img(crate::art::icon(chevron, Shade::Muted))
            .flex_none()
            .size(px(14.))),
    ];
    // Open, the prize has its own line.
    let detail = match (&event.prize, open) {
        (Some(_), true) => "",
        _ => &event.detail,
    };
    let head = content(tile, &event.name, detail, event.won || open, right, p);
    let white = p.panel;
    let row = div()
        .id(SharedString::from(id.clone()))
        .flex()
        .flex_col()
        .rounded(px(12.))
        .cursor_pointer()
        .hover(move |style| style.bg(white))
        .child(head.px(px(ROW_X)))
        .when(open, |row| {
            row.bg(p.panel)
                .child(div().h(px(1.)).w_full().bg(p.line))
                .child(opened(event, p))
        })
        .on_click(cx.listener(move |this, _, _, cx| {
            this.career.open = (this.career.open != Some(at)).then_some(at);
            cx.notify();
        }));
    any(crate::pad::reveal(id, ui::pad_focus(row, p.panel), cx))
}

fn opened(event: &EventLine, p: &Palette) -> gpui::Div {
    let part = |icon: Icon, head: String, text: String, strong: bool| {
        div()
            .flex()
            .flex_row()
            .gap(px(14.))
            .child(
                // The icons stand under the tile's.
                div().flex_none().w(px(36.)).flex().justify_center().child(
                    img(crate::art::icon(icon, Shade::Muted))
                        .mt(px(2.))
                        .size(px(18.)),
                ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(1.))
                    .child(small(p, head))
                    .when(!text.is_empty(), |part| {
                        part.child(
                            div()
                                .text_size(px(if strong { 15. } else { 13. }))
                                .line_height(px(20.))
                                .when(strong, |text| text.font_weight(FontWeight::MEDIUM))
                                .child(text),
                        )
                    }),
            )
    };
    let prize = event.prize.clone().map(|car| {
        let head = t("Carro de prêmio", "Prize car").to_string();
        part(Icon::Prize, head, car, true)
    });
    let chips = event.chips.iter().map(|(text, medal)| {
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.))
            .h(px(26.))
            .px(px(10.))
            .rounded(px(999.))
            .bg(p.panel_2)
            .text_size(px(12.))
            .children(medal.map(|medal| dot(p.medals[medal])))
            .child(text.clone())
    });
    let who = event.text.clone().map(|(head, names)| {
        let icon = if event.medal.is_some() || names.is_empty() {
            Icon::Info
        } else {
            Icon::Car
        };
        part(icon, head, names, false)
    });
    div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .px(px(ROW_X))
        .py(px(16.))
        .children(prize)
        .when(!event.chips.is_empty(), |body| {
            body.child(
                div()
                    .pl(px(50.))
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(6.))
                    .children(chips),
            )
        })
        .children(who)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memcard::gt4::LicenseTest;

    #[test]
    fn the_options_change_what_a_race_takes() {
        let classic = Rules {
            years: (None, Some(1970)),
            license: Some(2),
            ..Rules::default()
        };
        let mut rules = classic.clone();
        rules.classics_to_1979(100);
        assert_eq!(rules, classic);
        rules.classics_to_1979(2862);
        assert_eq!(rules.years, (None, Some(1979)));
        rules.any_car();
        assert_eq!((rules.years, rules.license), ((None, None), Some(2)));
    }

    #[test]
    fn a_search_leaves_marks_and_capitals_out() {
        assert_eq!(plain("Nissan SKYLINE GT-R '99"), "nissanskylinegtr99");
    }

    #[test]
    fn a_time_reads_as_in_the_game() {
        assert_eq!(time_text(83_456), "1'23.456");
        assert_eq!(time_text(5_007), "0'05.007");
    }

    #[test]
    fn a_career_has_its_firsts_and_its_round_numbers() {
        let win = |championship| Happened::Race(1, 0, None, championship);
        let mut what = vec![Happened::Got(1, 2), Happened::Race(1, 3, None, false)];
        what.extend([Happened::Got(1, 4), win(false), Happened::Run(6)]);
        what.extend((0..9).map(|n| win(n == 0)));
        // A license of two tests: silver, failed, then gold.
        what.extend([(10, 10), (11, 15), (11, 9)].map(|(id, r)| Happened::License(id, r, None)));
        what.resize(100, Happened::Nothing);
        let world = World::of_races(vec![10, 11]);
        let test = |unit| LicenseTest {
            label: String::new(),
            unit,
            ranking: 0,
            limits: [0; 3],
        };
        let licenses = [License {
            category: "l0b",
            tests: vec![test(0), test(1)],
            prizes: [None; 3],
        }];
        let entry = |(n, what)| Entry {
            day: FIRST_DAY + n as u32,
            what,
        };
        let mut diary: Vec<Entry> = what.into_iter().enumerate().map(entry).collect();
        let found = |diary: &[Entry]| -> Vec<(u32, Icon)> {
            let found = milestones(diary, &licenses, &world, &HashMap::new());
            found.iter().map(|found| (found.day, found.icon)).collect()
        };
        let all = [
            (1, Icon::Bought),
            (3, Icon::Prize),
            (4, Icon::Race),
            (5, Icon::Speed),
            (6, Icon::Trophy),
            (14, Icon::Race),
            (17, Icon::Points),
            (17, Icon::License),
            (100, Icon::Days),
        ];
        assert_eq!(found(&diary), all);
        // A diary that lost its first days.
        diary.remove(0);
        assert!(found(&diary).is_empty());
    }

    #[test]
    fn a_day_says_what_happened_and_its_kind() {
        let (world, names) = (World::default(), HashMap::new());
        let read = |what| {
            let entry = Entry {
                day: FIRST_DAY + 136,
                what,
            };
            day(&entry, &world, &names)
        };
        let is = |what, says: &str, kind| {
            let day = read(what).unwrap();
            assert!(day.detail.contains(says), "{day:?}");
            assert_eq!((day.kind, day.number), (kind, 137));
        };
        assert_eq!(read(Happened::Nothing), None);
        let lap = Some(83_456);
        is(Happened::Race(1, 0, lap, false), "1'23.456", Kind::Race);
        is(Happened::Race(1, 2, None, false), "", Kind::Race);
        // Only one not finished says its result.
        assert!(
            !read(Happened::Race(1, 15, None, false))
                .unwrap()
                .detail
                .is_empty()
        );
        is(Happened::Race(1, 15, lap, false), "1'23.456", Kind::Race);
        let time = Some(5_007);
        is(Happened::Mission(1, 0, time), "0'05.007", Kind::Mission);
        is(Happened::License(1, 0, time), "0'05.007", Kind::License);
        is(Happened::Sold(1, 900), "900 Cr.", Kind::Sold);
        // The most the diary keeps: the price was this or more.
        is(Happened::Sold(1, u16::MAX), "535+ Cr.", Kind::Sold);
        is(Happened::Got(1, 1), "", Kind::Bought);
        is(Happened::Got(1, 4), "", Kind::Prize);
    }

    #[test]
    fn a_long_list_draws_only_what_is_in_view() {
        let (view, all) = (560., 2922);
        assert_eq!(drawn(0., view, all), 0..17);
        assert_eq!(drawn(100. * ROW_H, view, all), 94..117);
        // At its end, and past it after the list got shorter.
        assert_eq!(drawn(2912. * ROW_H, view, all).end, all);
        assert_eq!(drawn(2912. * ROW_H, view, 40), 29..40);
        assert_eq!(drawn(0., view, 3), 0..3);
    }

    /// `GT4_CARD=<card.ps2> GT4_ISO=<iso> cargo test -- --ignored`: prints the page of a real card.
    #[test]
    #[ignore]
    fn reads_a_real_career() {
        let env = |name: &str| PathBuf::from(std::env::var(name).expect(name));
        let files = CardFiles {
            root: std::env::temp_dir(),
            card: env("GT4_CARD"),
            keep: None,
            iso: Some(env("GT4_ISO")),
        };
        let start = std::time::Instant::now();
        let (career, _) = load(&files, None).unwrap();
        eprintln!("day {} read in {:?}", career.today, start.elapsed());
        eprintln!("complete {:?}", career.complete);
        assert_eq!(career.cars.len(), 722);
        for car in &career.cars {
            let (name, detail, note) = (&car.name, &car.detail, &car.note);
            assert!(!detail.is_empty(), "{name}");
            eprintln!("car {} {name}: {detail} [{note}]", car.owned);
        }
        for group in &career.events {
            for event in &group.events {
                let (name, detail, note) = (&event.name, &event.detail, &event.note);
                eprintln!("event {} {name}: {detail} [{note}]", group.name);
                eprintln!("  {} {:?} {:?}", event.won, event.chips, event.text);
            }
        }
        let Summary {
            tests,
            totals,
            milestones,
            ..
        } = &career.summary;
        for total in totals {
            let Total {
                name,
                number,
                unit,
                note,
                ..
            } = total;
            eprintln!("{name}: {number} {unit} {note:?}");
        }
        for found in milestones {
            eprintln!("{found:?}");
        }
        eprintln!("{tests:?}");
        for day in &career.days {
            eprintln!("{day:?}");
        }
    }
}
