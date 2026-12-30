//! The Career page, reached from the book on Home: the save on the memory card read against the player's disc, in three
//! sections. Cars (#427) has the game's 722 cars, the ones owned and where to get the others; Events (#429) what is won and
//! what is left, the prize cars, the rules and the cars of the garage that can enter; Diary (#430) the totals and the days.
//!
//! Each section is the same two columns: on the left its number, the largest thing on the page, and its groups; on the right
//! the lines of the chosen group, or of what is typed in the search. Nothing is written: the page shows the last save, read
//! when it opens and when the window comes back to the front. The disc is read once.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use gpui::{
    AnyElement, AppContext, Context, Entity, FontWeight, InteractiveElement, ParentElement,
    ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Subscription, Window, canvas,
    div, img, point, prelude::FluentBuilder, px,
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
    Disc, Entry, Event, FIRST_DAY, Gt4Save, Happened, Medal, Owned, World, civil,
};
use crate::state::CardFiles;
use crate::theme::Palette;
use crate::ui::{self, any, muted, small};

use super::card::gt4::{hall_name, license_name, medal_name, test_name};

const BAR_H: f32 = 52.;
const SIDE_W: f32 = 300.;
const ROW_X: f32 = 14.;
/// The most lines a search shows.
const FOUND: usize = 80;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Section {
    #[default]
    Cars,
    Events,
    Diary,
}

/// What of a section's lines shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Only {
    #[default]
    All,
    /// Missing cars, events left, races.
    First,
    /// Owned cars, events won, cars got and sold.
    Second,
}

/// The save and the disc, worked out for the page.
struct Career {
    /// The game's day, 1 the first one.
    today: u32,
    cars: Vec<CarLine>,
    events: Vec<EventGroup>,
    /// Races won of the 589 that Home's "Complete" counts.
    complete: (usize, usize),
    summary: Vec<(&'static str, Vec<Line>)>,
    /// Newest first, each with its days, newest first.
    months: Vec<Month>,
}

/// A year and month with its days: what each says and its kind.
type Month = ((i32, u32), Vec<(Line, Only)>);

struct CarLine {
    maker: &'static str,
    owned: bool,
    /// In a used car lot today.
    lot: bool,
    line: Line,
}

struct EventGroup {
    name: String,
    events: Vec<EventLine>,
}

struct EventLine {
    won: bool,
    line: Line,
    details: Vec<String>,
}

/// A line of a list: what it is, and at the right what there is to say about it.
#[derive(Clone, Debug, PartialEq)]
struct Line {
    text: String,
    note: String,
}

fn line(text: impl Into<String>, note: impl Into<String>) -> Line {
    Line {
        text: text.into(),
        note: note.into(),
    }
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
    Ok((Career::new(&save, disc, world), known))
}

impl Career {
    fn new(save: &Gt4Save, disc: &Disc, world: &World) -> Career {
        let garage = save.garage();
        let today = save.days() + 1;
        let units = disc.completion();
        let won = units.iter().filter(|&&unit| save.won_on_card(unit)).count();
        let names = race_names(disc);
        let diary = save.diary();
        Career {
            today,
            cars: car_lines(&garage, disc, world, today),
            events: event_groups(save, &garage, disc, world),
            complete: (won, units.len()),
            summary: summary(save, &garage, &diary, world, &names),
            months: months(&diary, world, &names),
        }
    }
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
        let note = match have.get(&car.id) {
            Some(&(count, meters)) => {
                let km = ui::thousands(meters as u64 / 1000);
                match count {
                    1 => format!("{km} km"),
                    _ => tr!(
                        "{count} na garagem · {km} km",
                        "{count} in the garage · {km} km"
                    ),
                }
            }
            None => sources(car, &prizes, world, today),
        };
        CarLine {
            maker: car.maker,
            owned: have.contains_key(&car.id),
            lot: world
                .next_used(car.id, today)
                .is_some_and(|(day, _)| day == today),
            line: line(car.name.clone(), note),
        }
    };
    let mut lines: Vec<CarLine> = world.cars.iter().map(line).collect();
    lines.sort_by_key(|car| car.maker.to_lowercase());
    lines
}

/// Where a car comes from: a dealer, a prize and the next day of a used car lot, the ones there are.
fn sources(car: &Car, prizes: &HashMap<u32, String>, world: &World, today: u32) -> String {
    let mut sources = Vec::new();
    if car.dealer && car.price > 0 {
        let price = ui::thousands(car.price as u64);
        sources.push(tr!("Concessionária, {price} Cr.", "Dealer, {price} Cr."));
    }
    if let Some(prize) = prizes.get(&car.id) {
        sources.push(prize.clone());
    }
    if let Some((day, _)) = world.next_used(car.id, today) {
        sources.push(match day - today {
            0 => t("Usado, à venda agora", "Used, on sale now").to_string(),
            1 => t("Usado, amanhã", "Used, tomorrow").to_string(),
            days => tr!("Usado, em {days} dias", "Used, in {days} days"),
        });
    }
    sources.join(" · ")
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

fn event_groups(save: &Gt4Save, garage: &[Owned], disc: &Disc, world: &World) -> Vec<EventGroup> {
    let car_name = |id: u32| world.car(id).map(|car| car.name.clone());
    let event = |(name, event): (String, &Event)| {
        let rules = event.races.first().and_then(|&unit| world.rules.get(unit));
        let won = save.event_won_on_card(event);
        let races = event.races.iter().filter(|&&unit| save.won_on_card(unit));
        let mut details = Vec::new();
        if event.races.len() > 1 {
            let (races, total) = (races.count(), event.races.len());
            details.push(match event.championship {
                Some(_) => tr!(
                    "Campeonato de {total} corridas",
                    "Championship of {total} races"
                ),
                None => tr!(
                    "{races} de {total} corridas vencidas",
                    "{races} of {total} races won"
                ),
            });
        }
        if let Some(rules) = rules {
            details.extend(rule_texts(rules));
            details.push(entrants(rules, garage, world));
        }
        EventLine {
            won,
            line: line(name, event.prize.and_then(car_name).unwrap_or_default()),
            details,
        }
    };
    let mut groups: Vec<EventGroup> = event_lists(disc)
        .into_iter()
        .map(|(name, events)| EventGroup {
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
            line: line(
                tr!("Missão {}", "Mission {}", n + 1),
                car.unwrap_or_default(),
            ),
            details: set.map_or_else(Vec::new, |(set, _)| {
                let (a, b) = (set.first, set.last);
                vec![tr!(
                    "O carro vem com o primeiro lugar nas missões {a} a {b}",
                    "The car comes with first place in missions {a} to {b}"
                )]
            }),
        }
    });
    groups.push(EventGroup {
        name: t("Missões", "Missions").into(),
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
            let [gold, silver, bronze] = test.limits.map(time_text);
            EventLine {
                won: medal != Medal::None,
                line: line(test_name(test), note.join(" · ")),
                details: vec![tr!(
                    "Ouro {gold} · Prata {silver} · Bronze {bronze}",
                    "Gold {gold} · Silver {silver} · Bronze {bronze}"
                )],
            }
        });
        groups.push(EventGroup {
            name: license_name(license.category).into(),
            events: tests.collect(),
        });
    }
    groups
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

/// The cars of the garage that an event takes or, with none, some of the game's that it does.
fn entrants(rules: &Rules, garage: &[Owned], world: &World) -> String {
    if rules.aspiration.is_some() {
        return t(
            "O save não diz quais carros da garagem têm turbo",
            "The save does not say which cars of the garage have a turbo",
        )
        .into();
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
        return tr!(
            "Nenhum carro da garagem pode entrar. Modelos que servem: {models}",
            "No car of the garage can enter. Models that fit: {models}"
        );
    }
    let mut text = tr!("Podem entrar: {}", "Can enter: {}", some_names(&can));
    if rules.power.is_some() {
        text += t(
            " (pela potência no save, que pode ser antiga)",
            " (by the power in the save, which may be old)",
        );
    }
    text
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

fn summary(
    save: &Gt4Save,
    garage: &[Owned],
    diary: &[Entry],
    world: &World,
    names: &HashMap<usize, String>,
) -> Vec<(&'static str, Vec<Line>)> {
    let totals = save.totals();
    let count = |n: u64| ui::thousands(n);
    let races: u32 = totals.places.iter().sum();
    let [first, second, third, rest @ ..] = totals.places;
    let career = vec![
        line(t("Corridas", "Races"), count(races as u64)),
        line(t("Vitórias", "Wins"), count(first as u64)),
        line(t("Segundos lugares", "Second places"), count(second as u64)),
        line(t("Terceiros lugares", "Third places"), count(third as u64)),
        line(
            t("Outros resultados", "Other results"),
            count(rest.iter().sum::<u32>() as u64),
        ),
        line(t("Prêmios em dinheiro", "Prize money"), {
            format!("{} Cr.", count(totals.prize_money))
        }),
        line(
            t("Carros de prêmio", "Prize cars"),
            count(totals.prize_cars as u64),
        ),
        line(t("Pontos A-Spec", "A-Spec points"), count(totals.points)),
        line(t("Distância em A-Spec", "A-Spec distance"), {
            format!("{} km", count(totals.meters.0 / 1000))
        }),
        line(t("Distância em B-Spec", "B-Spec distance"), {
            format!("{} km", count(totals.meters.1 / 1000))
        }),
    ];
    // What the diary still has: it keeps the last 2,922 days.
    let first_day = |found: &dyn Fn(&Entry) -> Option<String>| {
        diary
            .iter()
            .find_map(|entry| Some((entry.day, found(entry)?)))
    };
    let race = |id: u32| world.unit(id).and_then(|unit| names.get(&unit).cloned());
    let got = first_day(&|entry| match entry.what {
        Happened::Got(id, _) => world.car(id).map(|car| car.name.clone()),
        _ => None,
    });
    let win = first_day(&|entry| match entry.what {
        Happened::Race(id, 0, _) => race(id),
        _ => None,
    });
    let gold = first_day(&|entry| match entry.what {
        Happened::Mission(id, 0, _) => race(id),
        _ => None,
    });
    let whole = diary.first().is_none_or(|entry| entry.day <= FIRST_DAY);
    let milestones = [
        (t("Primeiro carro", "First car"), got),
        (t("Primeira vitória", "First win"), win),
        (t("Primeira missão vencida", "First mission won"), gold),
    ];
    let milestones = milestones
        .into_iter()
        .filter(|_| whole)
        .filter_map(|(what, found)| {
            let (day, name) = found?;
            Some(line(format!("{what}: {name}"), day_text(day)))
        });
    let mut driven: Vec<&Owned> = garage.iter().filter(|car| car.meters >= 1000).collect();
    driven.sort_by_key(|car| std::cmp::Reverse(car.meters));
    let driven = driven.into_iter().take(10).filter_map(|owned| {
        let km = ui::thousands(owned.meters as u64 / 1000);
        Some(line(world.car(owned.id)?.name.clone(), format!("{km} km")))
    });
    let mut parts = vec![(t("Carreira", "Career"), career)];
    parts.push((t("Marcos", "Milestones"), milestones.collect()));
    parts.push((
        t(
            "Hodômetros mais altos da garagem",
            "Highest odometers in the garage",
        ),
        driven.collect(),
    ));
    parts.retain(|(_, lines)| !lines.is_empty());
    parts
}

fn months(diary: &[Entry], world: &World, names: &HashMap<usize, String>) -> Vec<Month> {
    let mut months: BTreeMap<(i32, u32), Vec<(Line, Only)>> = BTreeMap::new();
    for entry in diary.iter().rev() {
        let (year, month, _) = civil(entry.day);
        if let Some((text, kind)) = entry_text(entry, world, names) {
            let day = (line(text, day_text(entry.day)), kind);
            months.entry((year, month)).or_default().push(day);
        }
    }
    months.into_iter().rev().collect()
}

/// What a day says; `None` for one with nothing in it.
fn entry_text(
    entry: &Entry,
    world: &World,
    names: &HashMap<usize, String>,
) -> Option<(String, Only)> {
    let car = |id| {
        let unknown = || t("Um carro", "A car").to_string();
        world.car(id).map_or_else(unknown, |car| car.name.clone())
    };
    let race = |id| {
        let name = world.unit(id).and_then(|unit| names.get(&unit).cloned());
        name.unwrap_or_else(|| t("Corrida", "Race").into())
    };
    let place = |place: u8| match place {
        0 => t("vitória", "won").to_string(),
        1..=5 => tr!("{}º lugar", "place {}", place + 1),
        _ => t("não terminou", "not finished").to_string(),
    };
    let timed = |text: String, ms: Option<u32>| match ms {
        Some(ms) => format!("{text}, {}", time_text(ms)),
        None => text,
    };
    Some(match entry.what {
        Happened::Nothing => return None,
        Happened::Got(id, how) => {
            let car = car(id);
            let text = match how {
                1 => tr!("{car}: comprado", "{car}: bought"),
                2 => tr!("{car}: comprado usado", "{car}: bought used"),
                3 => tr!("{car}: recebido em troca", "{car}: got in a trade"),
                _ => tr!("{car}: prêmio", "{car}: prize"),
            };
            (text, Only::Second)
        }
        Happened::Sold(id, price) => {
            let car = car(id);
            // The diary keeps no price above this one.
            let more = if price == u16::MAX { "+" } else { "" };
            let price = ui::thousands(price as u64);
            let text = tr!(
                "{car}: vendido por {price}{more} Cr.",
                "{car}: sold for {price}{more} Cr."
            );
            (text, Only::Second)
        }
        Happened::Race(id, result, best) => {
            let text = format!("{}: {}", race(id), place(result));
            let text = match best {
                Some(ms) => {
                    let lap = time_text(ms);
                    tr!("{text}, melhor volta {lap}", "{text}, best lap {lap}")
                }
                None => text,
            };
            (text, Only::First)
        }
        Happened::Mission(id, result, time) => (
            timed(format!("{}: {}", race(id), place(result)), time),
            Only::First,
        ),
        Happened::License(id, _, time) => (timed(race(id), time), Only::First),
        Happened::Part => (
            t("Rodas ou aerofólio", "Wheels or a wing").into(),
            Only::Second,
        ),
        Happened::Run(what) => {
            let text = match what {
                5 => "Photo Travel",
                6 => t("Teste de máquina", "Machine test"),
                _ => t("Treino livre", "Practice"),
            };
            (text.into(), Only::First)
        }
    })
}

/// `1'23.456`.
fn time_text(ms: u32) -> String {
    format!("{}'{:02}.{:03}", ms / 60_000, ms / 1000 % 60, ms % 1000)
}

fn month_name(month: u32) -> &'static str {
    const PT: [&str; 12] = [
        "Janeiro",
        "Fevereiro",
        "Março",
        "Abril",
        "Maio",
        "Junho",
        "Julho",
        "Agosto",
        "Setembro",
        "Outubro",
        "Novembro",
        "Dezembro",
    ];
    const EN: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let at = month as usize - 1;
    t(PT[at], EN[at])
}

/// `Dia 695 · 24/02` / `Day 695 · 02/24`.
fn day_text(day: u32) -> String {
    let (_, month, date) = civil(day);
    let number = ui::thousands(day.saturating_sub(FIRST_DAY) as u64 + 1);
    tr!(
        "Dia {number} · {date:02}/{month:02}",
        "Day {number} · {month:02}/{date:02}"
    )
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
    banners: Vec<gpui::Stateful<gpui::Div>>,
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
    let search = &state.search.as_ref().unwrap().input;
    let typed = plain(&search.read(cx).value());
    let view_w = f32::from(window.viewport_size().width);
    let page_w = (view_w * 0.82).clamp(1060., 1400.).min(view_w);
    let field = div().w(px(220.)).child(
        Styled::h(Input::new(search).focus_ring(false), px(34.))
            .bg(p.panel)
            .rounded(px(9.))
            .text_size(px(14.)),
    );
    let head = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .pt(px(BAR_H + 12.))
        .pb(px(18.))
        .child(sections(state.section, p, cx))
        .child(field);
    let body = match &state.career {
        Some(Ok(career)) => div()
            .flex()
            .flex_row()
            .flex_1()
            .min_h_0()
            .gap(px(28.))
            .child(side(state, career, p, cx))
            .child(lines(state, career, &typed, p, cx)),
        Some(Err(error)) => div().child(muted(p, error.clone()).text_size(px(15.))),
        None => div(),
    };
    any(div().size_full().child(
        div()
            .flex()
            .flex_col()
            .size_full()
            .max_w(px(page_w))
            .mx_auto()
            .px(px(28.))
            .child(head)
            .when(!banners.is_empty(), |page| {
                page.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .pb(px(12.))
                        .children(banners),
                )
            })
            .child(body),
    ))
}

fn sections(section: Section, p: &Palette, cx: &mut Context<Launcher>) -> gpui::Div {
    let names = [
        (Section::Cars, "career-cars", t("Carros", "Cars")),
        (Section::Events, "career-events", t("Eventos", "Events")),
        (Section::Diary, "career-diary", t("Diário", "Diary")),
    ];
    div()
        .flex()
        .flex_row()
        .gap(px(24.))
        .children(names.map(|(to, id, name)| {
            let tab = div()
                .id(id)
                .cursor_pointer()
                .rounded(px(6.))
                .text_size(px(20.))
                .font_weight(FontWeight::LIGHT)
                .text_color(if to == section { p.text } else { p.muted })
                .child(name)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let state = &mut this.career;
                    (state.section, state.only, state.open) = (to, Only::All, None);
                    state.side.set_offset(point(px(0.), px(0.)));
                    state.list.set_offset(point(px(0.), px(0.)));
                    cx.notify();
                }));
            ui::pad_focus(tab, p.panel)
        }))
}

/// A scrolling column whose scroll follows the controller's focus.
fn scrolling(
    id: &'static str,
    scroll: &ScrollHandle,
    children: Vec<AnyElement>,
) -> gpui::Stateful<gpui::Div> {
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

/// The left column: the section's number and its groups.
fn side(state: &State, career: &Career, p: &Palette, cx: &mut Context<Launcher>) -> AnyElement {
    let (number, of, part) = match state.section {
        Section::Cars => {
            let (have, all) = (
                career.cars.iter().filter(|c| c.owned).count(),
                career.cars.len(),
            );
            (
                have.to_string(),
                tr!("de {all} carros", "of {all} cars"),
                have as f32 / all.max(1) as f32,
            )
        }
        Section::Events => {
            // Cut to one decimal, as the game does.
            let (won, all) = career.complete;
            let tenths = won * 1000 / all.max(1);
            let mark = if prep::i18n::en() { '.' } else { ',' };
            (
                match tenths {
                    1000 => "100%".to_string(),
                    _ => format!("{}{mark}{}%", tenths / 10, tenths % 10),
                },
                t("do jogo", "of the game").to_string(),
                won as f32 / all.max(1) as f32,
            )
        }
        Section::Diary => (
            ui::thousands(career.today as u64),
            t("dias de carreira", "career days").to_string(),
            0.,
        ),
    };
    let top = div()
        .flex()
        .flex_col()
        .px(px(ROW_X))
        .pb(px(18.))
        .child(
            div()
                .flex()
                .flex_row()
                .items_baseline()
                .gap(px(8.))
                .child(
                    div()
                        .text_size(px(56.))
                        .line_height(px(60.))
                        .font_weight(FontWeight::LIGHT)
                        .child(number),
                )
                .child(muted(p, of).text_size(px(14.))),
        )
        .when(state.section != Section::Diary, |top| {
            top.child(ui::bar(p.line, p.ink, part))
        });
    let chosen = state.group[state.section as usize];
    let rows = groups(state.section, career)
        .into_iter()
        .enumerate()
        .map(|(n, (name, count))| {
            let id = format!("career-group-{n}");
            let row = div()
                .id(SharedString::from(id.clone()))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(10.))
                .h(px(38.))
                .px(px(ROW_X))
                .rounded(px(10.))
                .cursor_pointer()
                .when(n == chosen, |row| row.bg(p.panel))
                .child(div().truncate().text_size(px(14.)).child(name))
                .child(small(p, count).flex_none())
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
        .flex()
        .flex_col()
        .flex_none()
        .w(px(SIDE_W))
        .h_full()
        .child(top)
        .child(
            div()
                .flex_1()
                .min_h_0()
                .child(scrolling("career-side", &state.side, rows)),
        ))
}

/// The makers in the order of the cars' lines.
fn makers(career: &Career) -> Vec<&'static str> {
    let mut makers: Vec<_> = career.cars.iter().map(|car| car.maker).collect();
    makers.dedup();
    makers
}

/// A section's groups, each with its count.
fn groups(section: Section, career: &Career) -> Vec<(String, String)> {
    match section {
        Section::Cars => {
            let count = |cars: Vec<&CarLine>| {
                let owned = cars.iter().filter(|car| car.owned).count();
                format!("{owned}/{}", cars.len())
            };
            let name = t("Usados desta semana", "Used cars this week").to_string();
            let lots = career.cars.iter().filter(|car| car.lot).collect();
            let group = |maker: &'static str| {
                let cars = career.cars.iter().filter(|car| car.maker == maker);
                (maker.to_string(), count(cars.collect()))
            };
            let makers = makers(career).into_iter().map(group);
            std::iter::once((name, count(lots))).chain(makers).collect()
        }
        Section::Events => {
            let group = |group: &EventGroup| {
                let won = group.events.iter().filter(|event| event.won).count();
                (group.name.clone(), format!("{won}/{}", group.events.len()))
            };
            career.events.iter().map(group).collect()
        }
        Section::Diary => {
            let summary = (t("Resumo", "Summary").to_string(), String::new());
            let month = |((year, month), days): &Month| {
                let name = month_name(*month);
                (format!("{name} {year}"), days.len().to_string())
            };
            let months = career.months.iter().map(month);
            std::iter::once(summary).chain(months).collect()
        }
    }
}

/// The right column: the filter and the lines of the chosen group, or of what is searched.
fn lines(
    state: &State,
    career: &Career,
    typed: &str,
    p: &Palette,
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let chosen = state.group[state.section as usize];
    let found = |text: &str| plain(text).contains(typed);
    let mut rows: Vec<AnyElement> = Vec::new();
    let mut total = 0;
    match state.section {
        Section::Cars => {
            // The first group is the lots'.
            let maker = chosen.checked_sub(1).map(|n| makers(career)[n]);
            let of = career.cars.iter().filter(|car| match typed {
                "" => maker.map_or(car.lot, |maker| car.maker == maker),
                _ => found(&car.line.text),
            });
            for car in of.filter(|car| shows(state.only, car.owned)) {
                total += 1;
                if total <= FOUND || typed.is_empty() {
                    let id = format!("career-car-{total}");
                    rows.push(row(id, &car.line, car.owned, p, cx));
                }
            }
        }
        Section::Events => {
            for (g, group) in career.events.iter().enumerate() {
                for (n, event) in group.events.iter().enumerate() {
                    let wanted = match typed {
                        "" => g == chosen,
                        _ => found(&event.line.text) || found(&event.line.note),
                    };
                    if !wanted || !shows(state.only, event.won) {
                        continue;
                    }
                    total += 1;
                    if total <= FOUND || typed.is_empty() {
                        rows.push(event_row((g, n), event, state.open == Some((g, n)), p, cx));
                    }
                }
            }
        }
        Section::Diary if typed.is_empty() && chosen == 0 => {
            for (title, lines) in &career.summary {
                rows.push(any(div()
                    .px(px(ROW_X))
                    .pt(px(if rows.is_empty() { 0. } else { 24. }))
                    .pb(px(6.))
                    .text_size(px(20.))
                    .font_weight(FontWeight::LIGHT)
                    .child(*title)));
                for line in lines {
                    let id = format!("career-line-{}", rows.len());
                    rows.push(row(id, line, true, p, cx));
                }
            }
            total = rows.len();
        }
        Section::Diary => {
            for (n, (_, days)) in career.months.iter().enumerate() {
                for (line, kind) in days {
                    let wanted = match typed {
                        "" => n + 1 == chosen,
                        _ => found(&line.text),
                    };
                    if !wanted || !(state.only == Only::All || state.only == *kind) {
                        continue;
                    }
                    total += 1;
                    if total <= FOUND || typed.is_empty() {
                        rows.push(row(format!("career-day-{total}"), line, true, p, cx));
                    }
                }
            }
        }
    }
    if total == 0 {
        rows.push(any(muted(p, t("Nada aqui.", "Nothing here."))
            .px(px(ROW_X))
            .py(px(10.))));
    } else if !typed.is_empty() && total > FOUND {
        let more = total - FOUND;
        rows.push(any(small(p, tr!("e mais {more}", "and {more} more"))
            .px(px(ROW_X))
            .py(px(10.))));
    }
    let summary = state.section == Section::Diary && chosen == 0 && typed.is_empty();
    any(div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .h_full()
        .when(!summary, |list| list.child(filter(state, p, cx)))
        .child(
            div()
                .flex_1()
                .min_h_0()
                .child(scrolling("career-list", &state.list, rows)),
        ))
}

/// Whether a line that is `done` (owned, won) shows.
fn shows(only: Only, done: bool) -> bool {
    match only {
        Only::All => true,
        Only::First => !done,
        Only::Second => done,
    }
}

fn filter(state: &State, p: &Palette, cx: &mut Context<Launcher>) -> gpui::Div {
    let names = match state.section {
        Section::Cars => [
            t("Todos", "All"),
            t("Faltam", "Missing"),
            t("Tenho", "Owned"),
        ],
        Section::Events => [t("Todos", "All"), t("Faltam", "Left"), t("Vencidos", "Won")],
        Section::Diary => [
            t("Tudo", "All"),
            t("Na pista", "On track"),
            t("Garagem", "Garage"),
        ],
    };
    let chips = [Only::All, Only::First, Only::Second]
        .into_iter()
        .zip(names);
    div()
        .flex()
        .flex_row()
        .gap(px(6.))
        .px(px(ROW_X - 10.))
        .pb(px(10.))
        .children(chips.map(|(only, name)| {
            let on = only == state.only;
            let chip = div()
                .id(name)
                .px(px(10.))
                .h(px(28.))
                .flex()
                .items_center()
                .rounded(px(999.))
                .cursor_pointer()
                .text_size(px(13.))
                .text_color(if on { p.text } else { p.muted })
                .when(on, |chip| chip.bg(p.panel))
                .child(name)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.career.only = only;
                    this.career.open = None;
                    this.career.list.set_offset(point(px(0.), px(0.)));
                    cx.notify();
                }));
            ui::pad_focus(chip, p.panel)
        }))
}

/// A line's content; one that is not `done` is in gray.
fn content(line: &Line, done: bool, p: &Palette) -> gpui::Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(16.))
        .min_h(px(42.))
        .child(
            div()
                .truncate()
                .text_size(px(15.))
                .text_color(if done { p.text } else { p.muted })
                .child(line.text.clone()),
        )
        .child(small(p, line.note.clone()).flex_none())
}

fn row(id: String, line: &Line, done: bool, p: &Palette, cx: &mut Context<Launcher>) -> AnyElement {
    let row = div()
        .id(SharedString::from(id.clone()))
        .px(px(ROW_X))
        .rounded(px(10.))
        .child(content(line, done, p));
    // A tab stop, so the controller can scroll the list.
    any(crate::pad::reveal(id, ui::pad_focus(row, p.panel), cx))
}

fn event_row(
    at: (usize, usize),
    event: &EventLine,
    open: bool,
    p: &Palette,
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let id = format!("career-event-{}-{}", at.0, at.1);
    let icon = if open { Icon::Open } else { Icon::Closed };
    let head = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.))
        .child(
            img(crate::art::icon(icon, Shade::Muted))
                .flex_none()
                .size(px(14.)),
        )
        .child(content(&event.line, event.won, p).flex_1().min_w_0());
    let row = div()
        .id(SharedString::from(id.clone()))
        .px(px(ROW_X))
        .rounded(px(10.))
        .cursor_pointer()
        .when(open, |row| row.bg(p.panel))
        .child(head)
        .when(open, |row| {
            let details = event
                .details
                .iter()
                .map(|text| muted(p, text.clone()).text_size(px(13.)));
            row.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .pl(px(22.))
                    .pb(px(14.))
                    .children(details),
            )
        })
        .on_click(cx.listener(move |this, _, _, cx| {
            this.career.open = (this.career.open != Some(at)).then_some(at);
            cx.notify();
        }));
    any(crate::pad::reveal(id, ui::pad_focus(row, p.panel), cx))
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn a_day_says_what_happened_and_its_kind() {
        let (world, names) = (World::default(), HashMap::new());
        let text = |what| {
            let entry = Entry {
                day: FIRST_DAY,
                what,
            };
            entry_text(&entry, &world, &names)
        };
        let is = |what, says: &str, kind| {
            let (text, found) = text(what).unwrap();
            assert!(text.contains(says), "{text}");
            assert_eq!(found, kind);
        };
        assert_eq!(text(Happened::Nothing), None);
        is(Happened::Race(1, 0, Some(83_456)), "1'23.456", Only::First);
        is(Happened::Race(1, 2, None), "3", Only::First);
        is(
            Happened::Mission(1, 0, Some(5_007)),
            "0'05.007",
            Only::First,
        );
        is(Happened::Sold(1, 900), "900 Cr.", Only::Second);
        // The most the diary keeps: the price was this or more.
        is(Happened::Sold(1, u16::MAX), "535+ Cr.", Only::Second);
        is(Happened::Got(1, 4), "", Only::Second);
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
            assert!(car.owned || !car.line.note.is_empty(), "{}", car.line.text);
            eprintln!("car {} {}: {}", car.owned, car.line.text, car.line.note);
        }
        for group in &career.events {
            for event in &group.events {
                let Line { text, note } = &event.line;
                let details = event.details.join(" | ");
                eprintln!(
                    "event {} {text} [{note}] {}: {details}",
                    group.name, event.won
                );
            }
        }
        for (title, lines) in &career.summary {
            eprintln!("{title}: {lines:?}");
        }
        for ((year, month), days) in &career.months {
            for (day, _) in days {
                eprintln!("{year}-{month} {} | {}", day.note, day.text);
            }
        }
    }
}
