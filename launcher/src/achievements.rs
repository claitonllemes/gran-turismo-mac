//! The achievements' catalogue (#375): reads `gt4/achievements/catalogue.txt`, the file the game reads too. The format
//! and what each condition kind means are in the README.md beside it; [`KINDS`] is the same table in code. The launcher
//! only shows the list: whether an achievement is earned is decided in the game (#373).

use std::collections::HashSet;
use std::sync::LazyLock;

use prep::i18n::t;

/// The catalogue is compiled in, so a launcher always has the one it was built with.
const FILE: &str = include_str!("../../gt4/achievements/catalogue.txt");

/// The repository's catalogue. The tests read the same text, so a launcher that was tested never panics here.
pub static CATALOGUE: LazyLock<Catalogue> =
    LazyLock::new(|| parse(FILE).expect("gt4/achievements/catalogue.txt"));

/// The groups, in the order the list shows them.
pub const GROUPS: [&str; 9] = [
    "career",
    "events",
    "special-condition",
    "makers",
    "endurance",
    "way-of-racing",
    "speed",
    "garage",
    "second-phase",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Bronze,
    Silver,
    Gold,
    Legendary,
}

impl Level {
    pub const ALL: [Level; 4] = [Level::Bronze, Level::Silver, Level::Gold, Level::Legendary];

    /// Legendary is a name, the same in both languages.
    pub fn name(self) -> &'static str {
        match self {
            Level::Bronze => "Bronze",
            Level::Silver => t("Prata", "Silver"),
            Level::Gold => t("Ouro", "Gold"),
            Level::Legendary => "Legendary",
        }
    }
}

#[derive(Debug)]
pub struct Achievement {
    /// Never changes once released: the file of what was earned (#376) names achievements by it.
    pub id: &'static str,
    pub group: &'static str,
    pub level: Level,
    /// 2 for the ones that stay out of the list and its total until they work (#379).
    pub phase: u32,
    en: &'static str,
    pt: &'static str,
    en_how: &'static str,
    pt_how: &'static str,
    pub when: Condition,
    /// How much a counting condition has to reach; `None` for a fact, which has no progress.
    pub target: Option<u32>,
}

impl Achievement {
    pub fn name(&self) -> &'static str {
        t(self.pt, self.en)
    }

    /// How to earn it, in one sentence.
    pub fn how(&self) -> &'static str {
        t(self.pt_how, self.en_how)
    }
}

#[derive(Debug)]
pub struct Condition {
    pub kind: &'static Kind,
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "the game evaluates conditions; here only the tests look inside"
        )
    )]
    pub params: Vec<(&'static str, &'static str)>,
}

impl Condition {
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "the game evaluates conditions; here only the tests look inside"
        )
    )]
    pub fn param(&self, name: &str) -> Option<&'static str> {
        self.params.iter().find(|p| p.0 == name).map(|p| p.1)
    }
}

/// What a set lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Of {
    Events,
    Missions,
    Cars,
}

#[derive(Debug)]
pub struct Set {
    pub id: &'static str,
    pub of: Of,
    /// Whether the members were compared with the player's disc.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "the game evaluates conditions; here only the tests look inside"
        )
    )]
    pub checked: bool,
    /// Its own members, then those of the sets it includes.
    pub members: Vec<&'static str>,
}

#[derive(Debug)]
pub struct Catalogue {
    pub achievements: Vec<Achievement>,
    pub sets: Vec<Set>,
}

impl Catalogue {
    /// The list as the player sees it, without the second phase.
    pub fn released(&self) -> impl Iterator<Item = &Achievement> + Clone {
        self.achievements.iter().filter(|a| a.phase == 1)
    }

    pub fn set(&self, id: &str) -> Option<&Set> {
        self.sets.iter().find(|s| s.id == id)
    }
}

/// What a condition's parameter holds.
#[derive(Clone, Copy, Debug)]
pub enum Value {
    /// A number, or `?` while nobody knows it.
    Number,
    Word(&'static [&'static str]),
    Set(Of),
}

#[derive(Debug)]
pub struct Param {
    pub name: &'static str,
    pub value: Value,
    pub required: bool,
}

#[derive(Debug)]
pub struct Kind {
    pub name: &'static str,
    /// It counts up to the achievement's target; otherwise it is a fact, true or not.
    pub counts: bool,
    pub params: &'static [Param],
}

const fn needs(name: &'static str, value: Value) -> Param {
    Param {
        name,
        value,
        required: true,
    }
}

const fn may(name: &'static str, value: Value) -> Param {
    Param {
        name,
        value,
        required: false,
    }
}

const fn count(name: &'static str, params: &'static [Param]) -> Kind {
    Kind {
        name,
        counts: true,
        params,
    }
}

const fn fact(name: &'static str, params: &'static [Param]) -> Kind {
    Kind {
        name,
        counts: false,
        params,
    }
}

const DRIVER: Param = may("driver", Value::Word(&["player"]));

/// Every condition there is. A new one is added here, in the README's table and in the game's evaluator.
pub const KINDS: &[Kind] = &[
    count("events-won", &[needs("set", Value::Set(Of::Events))]),
    count(
        "license-medals",
        &[needs("medal", Value::Word(&["bronze", "silver", "gold"]))],
    ),
    count("coffee-breaks", &[]),
    count("missions-completed", &[]),
    count("mission-sets", &[needs("set", Value::Set(Of::Missions))]),
    count("a-spec-km", &[]),
    count("game-percent", &[]),
    count("course-tests-one-car", &[]),
    count(
        "car-decades",
        &[needs("from", Value::Number), needs("to", Value::Number)],
    ),
    count("cars-owned", &[needs("set", Value::Set(Of::Cars))]),
    fact("used-car-bought", &[]),
    fact(
        "win",
        &[
            needs("of", Value::Word(&["race", "championship"])),
            may("set", Value::Set(Of::Events)),
            DRIVER,
            may("car", Value::Word(&["first"])),
            may("parts", Value::Word(&["none"])),
            may("ps-below", Value::Number),
            may("year-before", Value::Number),
            may("km-over", Value::Number),
            may("dirt-from", Value::Number),
            may("oil-km-over", Value::Number),
            may("start", Value::Word(&["last"])),
        ],
    ),
    fact("top-speed", &[needs("kmh-over", Value::Number)]),
    fact("car-power", &[needs("ps-over", Value::Number)]),
    fact(
        "acceleration",
        &[
            needs("to-kmh", Value::Number),
            needs("seconds-below", Value::Number),
            DRIVER,
        ],
    ),
];

/// A `[name]` block: the line of its header and its `key = value` lines, each with its line number.
struct Block {
    line: usize,
    name: &'static str,
    keys: Vec<(usize, &'static str, &'static str)>,
}

impl Block {
    fn error(&self, what: impl std::fmt::Display) -> String {
        format!("line {}: [{}] {what}", self.line, self.name)
    }

    fn only(&self, known: &[&str]) -> Result<(), String> {
        match self.keys.iter().find(|k| !known.contains(&k.1)) {
            Some((line, key, _)) => Err(format!("line {line}: unknown key \"{key}\"")),
            None => Ok(()),
        }
    }

    /// The value of a key that appears at most once.
    fn find(&self, key: &str) -> Result<Option<&'static str>, String> {
        let mut found = self.keys.iter().filter(|k| k.1 == key);
        let first = found.next();
        if let Some((line, ..)) = found.next() {
            return Err(format!("line {line}: \"{key}\" twice"));
        }
        Ok(first.map(|k| k.2))
    }

    fn get(&self, key: &str) -> Result<&'static str, String> {
        self.find(key)?
            .ok_or_else(|| self.error(format!("has no \"{key}\"")))
    }

    fn number(&self, key: &str) -> Result<Option<u32>, String> {
        self.find(key)?
            .map(|v| v.parse().map_err(|_| self.error(format!("{key} \"{v}\""))))
            .transpose()
    }

    /// The entries of a key that may repeat, `a | b` on each line.
    fn list(&self, key: &str) -> impl Iterator<Item = &'static str> {
        self.keys
            .iter()
            .filter(move |k| k.1 == key)
            .flat_map(|k| k.2.split('|').map(str::trim))
    }
}

fn blocks(text: &'static str) -> Result<Vec<Block>, String> {
    let mut blocks: Vec<Block> = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let (n, line) = (n + 1, line.trim());
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            blocks.push(Block {
                line: n,
                name,
                keys: Vec::new(),
            });
            continue;
        }
        // Only the first "=" separates: a condition's parameters have their own.
        let (key, value) = line
            .split_once('=')
            .map(|(k, v)| (k.trim(), v.trim()))
            .filter(|(k, v)| !k.is_empty() && !v.is_empty())
            .ok_or_else(|| format!("line {n}: not \"key = value\""))?;
        blocks
            .last_mut()
            .ok_or_else(|| format!("line {n}: before the first block"))?
            .keys
            .push((n, key, value));
    }
    Ok(blocks)
}

pub fn parse(text: &'static str) -> Result<Catalogue, String> {
    let blocks = blocks(text)?;
    let mut names = HashSet::new();
    if let Some(twice) = blocks.iter().find(|b| !names.insert(b.name)) {
        return Err(twice.error("twice"));
    }
    let (sets, achievements): (Vec<_>, Vec<_>) =
        blocks.iter().partition(|b| b.name.starts_with("set "));
    // Sets first: a condition names one, and one may include only sets above it.
    let mut catalogue = Catalogue {
        achievements: Vec::new(),
        sets: Vec::new(),
    };
    for block in sets {
        let set = set(block, &catalogue)?;
        catalogue.sets.push(set);
    }
    for block in achievements {
        let achievement = achievement(block, &catalogue)?;
        catalogue.achievements.push(achievement);
    }
    Ok(catalogue)
}

fn set(block: &Block, catalogue: &Catalogue) -> Result<Set, String> {
    block.only(&["of", "checked", "members", "includes"])?;
    let of = match block.get("of")? {
        "events" => Of::Events,
        "missions" => Of::Missions,
        "cars" => Of::Cars,
        other => return Err(block.error(format!("of \"{other}\""))),
    };
    let checked = match block.get("checked")? {
        "yes" => true,
        "no" => false,
        other => return Err(block.error(format!("checked \"{other}\""))),
    };
    let mut members: Vec<_> = block.list("members").collect();
    for id in block.list("includes") {
        let included = catalogue
            .set(id)
            .filter(|s| s.of == of)
            .ok_or_else(|| block.error(format!("includes \"{id}\", not a set above it")))?;
        members.extend(&included.members);
    }
    let mut seen = HashSet::new();
    if let Some(twice) = members.iter().find(|m| !seen.insert(**m)) {
        return Err(block.error(format!("has \"{twice}\" twice")));
    }
    if members.is_empty() || members.contains(&"") {
        return Err(block.error("has an empty member"));
    }
    Ok(Set {
        id: block.name["set ".len()..].trim(),
        of,
        checked,
        members,
    })
}

fn achievement(block: &Block, catalogue: &Catalogue) -> Result<Achievement, String> {
    block.only(&[
        "group", "level", "phase", "en", "pt", "en.how", "pt.how", "when", "target",
    ])?;
    let group = block.get("group")?;
    if !GROUPS.contains(&group) {
        return Err(block.error(format!("group \"{group}\"")));
    }
    let level = match block.get("level")? {
        "bronze" => Level::Bronze,
        "silver" => Level::Silver,
        "gold" => Level::Gold,
        "legendary" => Level::Legendary,
        other => return Err(block.error(format!("level \"{other}\""))),
    };
    let when = condition(block.get("when")?, catalogue).map_err(|e| block.error(e))?;
    let target = block.number("target")?;
    match target {
        Some(1..) if when.kind.counts => {}
        None if !when.kind.counts => {}
        _ if when.kind.counts => return Err(block.error("needs a target of 1 or more")),
        _ => return Err(block.error("has a target, but its condition does not count")),
    }
    Ok(Achievement {
        id: block.name,
        group,
        level,
        phase: block.number("phase")?.unwrap_or(1),
        en: block.get("en")?,
        pt: block.get("pt")?,
        en_how: block.get("en.how")?,
        pt_how: block.get("pt.how")?,
        when,
        target,
    })
}

/// `win of=race ps-below=100`: the kind, then its parameters.
fn condition(text: &'static str, catalogue: &Catalogue) -> Result<Condition, String> {
    let mut words = text.split_whitespace();
    let name = words.next().unwrap_or_default();
    let kind = KINDS
        .iter()
        .find(|k| k.name == name)
        .ok_or_else(|| format!("unknown condition \"{name}\""))?;
    let mut params: Vec<(&str, &str)> = Vec::new();
    for word in words {
        let (name, value) = word
            .split_once('=')
            .ok_or_else(|| format!("\"{word}\" is not name=value"))?;
        let param = kind
            .params
            .iter()
            .find(|p| p.name == name)
            .ok_or_else(|| format!("{} takes no \"{name}\"", kind.name))?;
        if params.iter().any(|p| p.0 == name) {
            return Err(format!("\"{name}\" twice"));
        }
        let good = match param.value {
            Value::Number => value == "?" || value.parse::<f32>().is_ok_and(|v| v > 0.0),
            Value::Word(known) => known.contains(&value),
            Value::Set(of) => catalogue.set(value).is_some_and(|s| s.of == of),
        };
        if !good {
            return Err(format!("{name} \"{value}\""));
        }
        params.push((name, value));
    }
    let missing = |p: &&Param| p.required && !params.iter().any(|(name, _)| *name == p.name);
    if let Some(param) = kind.params.iter().find(missing) {
        return Err(format!("{} needs \"{}\"", kind.name, param.name));
    }
    Ok(Condition { kind, params })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every id there is, in the file's order. A released id is never changed or removed: a new achievement only adds
    /// a line here.
    const IDS: [&str; 43] = [
        "first-keys",
        "bronze-license",
        "silver-license",
        "gold-license",
        "strong-coffee",
        "first-mission",
        "mission-underway",
        "mission-accomplished",
        "world-champion",
        "king-of-formula",
        "the-long-road",
        "legendary",
        "first-steps",
        "professional",
        "no-limits",
        "rising-sun",
        "route-66",
        "old-continent",
        "mud-on-the-tires",
        "off-the-road",
        "rally-master",
        "french-style",
        "muscle-car",
        "tea-time",
        "autobahn",
        "made-in-japan",
        "around-the-world",
        "all-nighter",
        "insomnia",
        "factory-fresh",
        "featherweight",
        "museum-piece",
        "first-love",
        "used-and-abused",
        "sloppy-owner",
        "spec-sheet",
        "300-club",
        "400-club",
        "timeline",
        "bloodline",
        "raw-power",
        "last-to-first",
        "blink-of-an-eye",
    ];

    fn get(id: &str) -> &'static Achievement {
        CATALOGUE.achievements.iter().find(|a| a.id == id).unwrap()
    }

    #[test]
    fn the_ids_are_the_ones_agreed() {
        let ids: Vec<_> = CATALOGUE.achievements.iter().map(|a| a.id).collect();
        assert_eq!(ids, IDS);
        assert_eq!(ids.iter().collect::<HashSet<_>>().len(), 43);
    }

    #[test]
    fn the_levels_add_up() {
        let of = |level| {
            let all = CATALOGUE.achievements.iter();
            all.filter(|a| a.level == level).count()
        };
        assert_eq!(of(Level::Bronze), 13);
        assert_eq!(of(Level::Silver), 20);
        assert_eq!(of(Level::Gold), 7);
        assert_eq!(of(Level::Legendary), 3);
    }

    #[test]
    fn the_second_phase_stays_out_of_the_first_release() {
        assert_eq!(CATALOGUE.released().count(), 41);
        let later: Vec<_> = CATALOGUE
            .achievements
            .iter()
            .filter(|a| a.phase != 1)
            .map(|a| (a.id, a.phase, a.group))
            .collect();
        let second = "second-phase";
        assert_eq!(
            later,
            [("last-to-first", 2, second), ("blink-of-an-eye", 2, second)]
        );
        assert!(CATALOGUE.released().all(|a| a.group != second));
    }

    /// The parser refuses an entry without one of the texts; here, what it cannot see: each is one sentence, and no
    /// description was left in the other language.
    #[test]
    fn both_languages_are_there() {
        for a in &CATALOGUE.achievements {
            assert!(!a.en.ends_with('.') && !a.pt.ends_with('.'), "{}", a.id);
            assert!(
                a.en_how.ends_with('.') && a.pt_how.ends_with('.'),
                "{}",
                a.id
            );
            assert_ne!(a.en_how, a.pt_how, "{}", a.id);
        }
    }

    #[test]
    fn every_condition_kind_is_used_and_documented() {
        let readme = include_str!("../../gt4/achievements/README.md");
        for kind in KINDS {
            let used = CATALOGUE
                .achievements
                .iter()
                .any(|a| a.when.kind.name == kind.name);
            assert!(used, "{} is not used", kind.name);
            for name in kind.params.iter().map(|p| p.name).chain([kind.name]) {
                assert!(
                    readme.contains(&format!("`{name}")),
                    "{name} is not documented"
                );
            }
        }
    }

    /// Where the target is a whole set, a set that changes after the disc check has to take its target with it.
    #[test]
    fn a_target_fits_its_set() {
        for a in &CATALOGUE.achievements {
            let (Some(target), Some(set)) = (a.target, a.when.param("set")) else {
                continue;
            };
            let size = CATALOGUE.set(set).unwrap().members.len() as u32;
            match a.id {
                "all-nighter" | "first-mission" | "mission-underway" => assert!(target < size),
                _ => assert_eq!(target, size, "{}", a.id),
            }
        }
    }

    /// Reads the player's disc when `GT4_ISO` names it (`cargo test -- --ignored`).
    #[test]
    #[ignore]
    fn every_event_and_car_is_on_the_disc() {
        let iso = std::env::var("GT4_ISO").expect("GT4_ISO");
        let labels = |table| crate::memcard::gt4::disc::labels(iso.as_ref(), table).unwrap();
        let (races, cars) = (labels("RACE"), labels("GENERIC_CAR"));
        for set in &CATALOGUE.sets {
            for member in &set.members {
                let found = match set.of {
                    // The event's first race: `am_sunday_0000` is won in `am_sunday_0001` and on, a championship has
                    // a row under its own name.
                    Of::Events => {
                        let own = member.replace("_0000", "_0001");
                        races.contains(&own)
                    }
                    Of::Missions => {
                        let (from, to) = member.split_once('-').unwrap();
                        [from, to].iter().all(|n| {
                            let n: u32 = n.parse().unwrap();
                            races.contains(&format!("usl0m{n:04}"))
                        })
                    }
                    Of::Cars => member
                        .split('/')
                        .all(|start| cars.iter().any(|c| c.starts_with(start))),
                };
                assert!(found, "[set {}] {member}", set.id);
            }
        }
    }

    #[test]
    fn every_set_was_compared_with_the_disc_and_no_number_is_missing() {
        assert!(CATALOGUE.sets.iter().all(|s| s.checked));
        for a in &CATALOGUE.achievements {
            assert!(a.when.params.iter().all(|p| p.1 != "?"), "{}", a.id);
        }
    }

    #[test]
    fn the_sets_agree_with_each_other() {
        let members = |id| &CATALOGUE.set(id).unwrap().members;
        assert_eq!(members("makers").len(), 49);
        for (part, whole) in [
            ("world-championship", "professional"),
            ("formula-gt", "extreme"),
            ("endurance-24h", "endurance"),
        ] {
            assert!(members(part).iter().all(|m| members(whole).contains(m)));
        }
        let mut next = 1;
        for range in members("missions") {
            let (from, to) = range.split_once('-').unwrap();
            assert_eq!(from.parse::<u32>().unwrap(), next);
            next = to.parse::<u32>().unwrap() + 1;
        }
        assert_eq!(Some(next - 1), get("mission-accomplished").target);
    }

    #[test]
    fn only_a_win_at_the_wheel_counts_for_the_way_of_racing() {
        for a in &CATALOGUE.achievements {
            let player = a.when.param("driver") == Some("player");
            assert_eq!(
                player,
                ["way-of-racing", "second-phase"].contains(&a.group),
                "{}",
                a.id
            );
        }
    }

    #[test]
    fn a_mistake_in_the_file_is_an_error_with_its_place() {
        let error = |text| parse(text).unwrap_err();
        assert_eq!(error("en = x"), "line 1: before the first block");
        assert_eq!(error("[a]\nen"), "line 2: not \"key = value\"");
        assert_eq!(error("[a]\ncolour = red"), "line 2: unknown key \"colour\"");
        assert_eq!(error("[a]\n[a]"), "line 2: [a] twice");
        assert_eq!(
            error("[set a]\nof = cars\nchecked = no\nmembers = R32 | R32"),
            "line 1: [set a] has \"R32\" twice"
        );
    }

    #[test]
    fn a_wrong_condition_is_refused() {
        let error = |text| condition(text, &CATALOGUE).unwrap_err();
        assert_eq!(error("wins"), "unknown condition \"wins\"");
        assert_eq!(error("events-won"), "events-won needs \"set\"");
        assert_eq!(error("events-won set=moon"), "set \"moon\"");
        assert_eq!(error("events-won set=missions"), "set \"missions\"");
        assert_eq!(
            error("coffee-breaks medal=gold"),
            "coffee-breaks takes no \"medal\""
        );
        assert_eq!(error("top-speed kmh-over=fast"), "kmh-over \"fast\"");
    }
}
