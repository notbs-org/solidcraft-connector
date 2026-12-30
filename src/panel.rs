//! What the panel inside SolidCraft shows, and what its buttons do. It follows the open design:
//! prices, stock and attributes change with every part a person adds.
use crate::{
    attributes::{Assignment, AttributeError, Catalog, Sheet},
    cad::{Assembly, Part},
    costs::{Costs, Facts, Market},
    delivery::{Delivery, delivery},
    live::{Live, Panel, clicks},
    mapping::{Issue, Plan, article_number},
    nabs::{Found, Nabs, NabsError},
    reuse::{Leaving, Warning, similar},
    solidcraft::CadError,
    sync::{Report, preview},
    text::{Language, explain},
};
use serde_json::{Map, Value, json};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

/// NABS tells nobody when a price or the stock changes, so it is asked again.
const NEWS: Duration = Duration::from_secs(30);
/// How long a design has to rest before it is read.
const REST: Duration = Duration::from_millis(400);
/// How long the outcome of a click stays, though its own changes make the panel new.
const SAID: Duration = Duration::from_secs(10);
/// Letters in one line of a notice, and of a value beside its name.
const WIDE: usize = 36;
const NARROW: usize = 19;

pub struct Session<'a> {
    live: &'a Live,
    panel: &'a Panel,
    nabs: &'a Nabs,
    language: Language,
    catalog: Catalog,
    market: Market,
    view: View,
    design: String,
    shown: Map<String, Value>,
}

/// Everything on the panel.
#[derive(Default)]
struct View {
    parts: Vec<Known>,
    plan: Option<Plan>,
    report: Option<Report>,
    delivery: Option<Delivery>,
    /// The part a person picked, by key.
    picked: Option<String>,
    stored: Assignment,
    /// What NABS already has for the picked part; the approved replacement comes first.
    offers: Vec<Found>,
    /// The one of them a person wants, by number.
    chosen: Option<String>,
    /// What the last click did; gone a little later.
    notice: Option<String>,
    /// Why NABS did not answer; gone when it does.
    trouble: Option<String>,
}

/// An article number with the components that carry it, or one component without a number.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Known {
    /// The article number; with a mark in front of the component when there is none.
    key: String,
    /// Empty without an article number.
    sku: String,
    name: String,
    /// Put together from others in the design, or the design itself.
    made: bool,
    components: Vec<String>,
    properties: BTreeMap<String, String>,
}

/// Follows the design until SolidCraft closes.
pub fn follow(live: &Live, panel: &Panel, nabs: &Nabs, language: Language) -> Result<(), CadError> {
    let mut session = Session {
        live,
        panel,
        nabs,
        language,
        catalog: Catalog::default(),
        market: Market::default(),
        view: View::default(),
        design: String::new(),
        shown: Map::new(),
    };
    // Clicks nobody waited for are not made up for later.
    clicks()?;
    let mut read_at = Some(Instant::now());
    let mut asked = None;
    let mut clicked = Instant::now();
    // Said once, not with every change.
    let mut refused = String::new();
    loop {
        if live.changed()? {
            read_at = Some(Instant::now() + REST);
        }
        let mut done = None;
        for click in clicks()? {
            done = Some(match session.act(&click) {
                Err(CadError::Refused(why)) => {
                    session.view.notice = Some(why);
                    Done::Nothing
                }
                other => other?,
            });
            clicked = Instant::now();
            read_at = Some(clicked);
        }
        let news = asked.is_none_or(|last: Instant| last.elapsed() > NEWS)
            || matches!(done, Some(Done::AskAgain));
        if !news && read_at.is_none_or(|at| at > Instant::now()) {
            continue;
        }
        read_at = None;
        if news {
            asked = Some(Instant::now());
        }
        if clicked.elapsed() > SAID {
            session.view.notice = None;
        }
        match session.refresh(news).and_then(|()| session.show()) {
            Ok(()) => refused.clear(),
            // Without a design there is nothing to read. The next change is another try.
            Err(CadError::Refused(why)) => {
                session.shown.clear();
                if why != refused {
                    eprintln!("SolidCraft: {why}");
                    refused = why;
                }
            }
            Err(error) => return Err(error),
        }
    }
}

enum Done {
    AskAgain,
    Nothing,
}

impl Session<'_> {
    fn refresh(&mut self, news: bool) -> Result<(), CadError> {
        let design = self.live.design()?;
        if design != self.design {
            self.design = design;
            self.view = View::default();
            // SolidCraft empties the panel with every design.
            self.shown.clear();
        }
        let assembly = self.live.read()?;
        self.view.parts = parts(&assembly);
        let plan = Plan::of(&assembly);
        let changed = self.view.plan.as_ref() != Some(&plan);
        self.view.plan = Some(plan);
        let trouble = self.ask(news, changed).err();
        if news || trouble.is_some() {
            self.view.trouble = trouble.map(|error| error.text(self.language));
        }
        Ok(())
    }

    fn ask(&mut self, news: bool, changed: bool) -> Result<(), NabsError> {
        if news {
            // Replaced whole, so an interruption never leaves half of it.
            let mut market = Market::default();
            market.ask(self.nabs, numbers(&self.view.parts))?;
            self.market = market;
            self.catalog = Catalog::load(self.nabs)?;
        }
        self.market.ask(self.nabs, numbers(&self.view.parts))?;
        if news && let Some(key) = self.view.picked.clone() {
            self.view.stored = self.stored(&key)?;
            self.view.offers = self.offers(&key)?;
        }
        if news || changed {
            self.view.report = None;
            if let Some(plan) = self.view.plan.as_ref().filter(|plan| !plan.blocked()) {
                self.view.report = Some(preview(self.nabs, plan)?);
            }
            self.view.delivery = None;
            if let Some(plan) = &self.view.plan {
                self.view.delivery = delivery(self.nabs, &plan.needs())?;
            }
        }
        Ok(())
    }

    /// The id NABS gave the article.
    fn article(&self, sku: &str) -> Option<&str> {
        Some(&self.market.facts(sku)?.article.as_ref()?.id)
    }

    fn stored(&self, sku: &str) -> Result<Assignment, NabsError> {
        match self.article(sku) {
            Some(id) => Assignment::load(self.nabs, id),
            None => Ok(Assignment::default()),
        }
    }

    /// What NABS has instead of a part, with prices and stock.
    fn offers(&mut self, key: &str) -> Result<Vec<Found>, NabsError> {
        let part = self.view.parts.iter().find(|part| part.key == key);
        let Some(part) = part.filter(|part| !part.made) else {
            return Ok(Vec::new());
        };
        let warning = self
            .market
            .facts(&part.sku)
            .and_then(|f| f.warning.as_ref());
        let successor = warning.and_then(|warning| warning.successor.clone());
        let first = successor.as_ref().map(|found| found.sku.clone());
        let mut offers = similar(self.nabs, &part.sku, &part.name)?;
        offers.retain(|found| Some(&found.sku) != first.as_ref());
        offers.splice(..0, successor);
        self.market
            .ask(self.nabs, offers.iter().map(|found| found.sku.as_str()))?;
        // What is in stock is worth more than a name that is a little closer.
        let free = |found: &Found| {
            let stock = self.market.facts(&found.sku)?.stock.as_ref()?;
            Some(stock.available.is_positive())
        };
        offers.sort_by_key(|found| {
            (
                Some(&found.sku) != first.as_ref(),
                free(found) != Some(true),
            )
        });
        Ok(offers)
    }

    fn act(&mut self, click: &Value) -> Result<Done, CadError> {
        self.view.notice = None;
        let action = click["action"].as_str().unwrap_or_default();
        let form = &click["form"];
        if action == "refresh" {
            return Ok(Done::AskAgain);
        }
        if action == "pick" {
            self.pick(click["row"].as_str().unwrap_or_default());
            return Ok(Done::Nothing);
        }
        if action == "choose" {
            let row = click["row"].as_str().unwrap_or_default();
            // The lines with the name belong to the article too.
            self.view.chosen = row.split_once('|').map(|(_, sku)| sku.to_owned());
            return Ok(Done::Nothing);
        }
        let say = |de: &str, en: &str| Some(self.language.pick(de, en).to_owned());
        // The form belongs to the article it was opened for, the buttons to the one on the panel.
        let key = match action {
            "value" => form["sku"].as_str(),
            _ => self.view.picked.as_deref(),
        };
        // What the design holds now, not what it held when the panel was drawn.
        let now = parts(&self.live.read()?);
        let Some(part) = key.and_then(|key| now.iter().find(|part| part.key == key)) else {
            self.view.notice = say("Zuerst ein Teil anklicken.", "Pick a part first.");
            return Ok(Done::Nothing);
        };
        match action {
            "value" => {
                let name = form["name"].as_str().unwrap_or_default().to_owned();
                let value = form["value"].as_str().unwrap_or_default().trim().to_owned();
                self.write(part, &BTreeMap::from([(name, value)]))?;
            }
            "send" | "take" => {
                match self.exchange(part, action == "send") {
                    Ok(notice) => self.view.notice = Some(notice),
                    Err(Trouble::Cad(error @ CadError::Lost(_))) => return Err(error),
                    Err(error) => self.view.notice = Some(error.text(self.language)),
                }
                return Ok(Done::AskAgain);
            }
            "use" => {
                let chosen = self.view.chosen.as_deref();
                let Some(new) = self.view.offers.iter().find(|o| Some(&*o.sku) == chosen) else {
                    self.view.notice = say(
                        "Zuerst einen Artikel aus der Liste anklicken.",
                        "Pick an article from the list first.",
                    );
                    return Ok(Done::Nothing);
                };
                let new = new.clone();
                for component in &part.components {
                    self.live.assign(component, &new.sku, &new.id)?;
                }
                self.view.parts = parts(&self.live.read()?);
                self.pick(&new.sku);
                let text = self.language.pick(
                    "eingetragen. Die Form im Modell bleibt, bitte vergleichen.",
                    "entered. The shape in the model stays, please compare.",
                );
                self.view.notice = Some(format!("{}: {text}", new.sku));
            }
            _ => {}
        }
        Ok(Done::Nothing)
    }

    fn pick(&mut self, key: &str) {
        let found = self.stored(key).and_then(|s| Ok((s, self.offers(key)?)));
        match found {
            Ok((stored, offers)) => {
                self.view.stored = stored;
                self.view.offers = offers;
                self.view.chosen = None;
                self.view.picked = Some(key.to_owned());
            }
            Err(error) => self.view.notice = Some(error.text(self.language)),
        }
    }

    fn write(&self, part: &Known, properties: &BTreeMap<String, String>) -> Result<(), CadError> {
        for component in &part.components {
            self.live.set_properties(component, properties)?;
        }
        Ok(())
    }

    /// Sends the design's values to NABS, or brings those of NABS into the design.
    fn exchange(&self, part: &Known, send: bool) -> Result<String, Trouble> {
        let Some(id) = self.article(&part.sku) else {
            let text = self.language.pick(
                "NABS kennt diesen Artikel noch nicht. Zuerst die Stückliste übernehmen.",
                "NABS does not know this article yet. Import the bill of materials first.",
            );
            return Ok(text.to_owned());
        };
        let stored = Assignment::load(self.nabs, id)?;
        if stored != self.view.stored {
            let text = self.language.pick(
                "In NABS hat sich inzwischen etwas geändert. Bitte prüfen und noch einmal klicken.",
                "Something has changed in NABS in the meantime. Please check and click again.",
            );
            return Ok(text.to_owned());
        }
        let sheet = Sheet::new(&self.catalog, &part.properties, &stored, self.language);
        let (count, de, en) = if send {
            (
                sheet.send(self.nabs, id)?,
                "an NABS gesendet",
                "sent to NABS",
            )
        } else {
            let found = sheet.take();
            self.write(part, &found)?;
            (found.len(), "aus NABS übernommen", "taken from NABS")
        };
        let how = self.language.pick(de, en);
        let nothing = self.language.pick("Nichts zu ändern", "Nothing to change");
        Ok(match count {
            0 => format!("{}: {nothing}", part.sku),
            _ => format!("{}: {count} {how}", part.sku),
        })
    }

    fn show(&mut self) -> Result<(), CadError> {
        let cells = self.view.cells(&self.market, &self.catalog, self.language);
        if cells != self.shown {
            self.live.show(self.panel, &cells)?;
            self.shown = cells;
        }
        Ok(())
    }
}

#[derive(Debug, thiserror::Error)]
enum Trouble {
    #[error(transparent)]
    Attribute(#[from] AttributeError),
    #[error(transparent)]
    Nabs(#[from] NabsError),
    #[error(transparent)]
    Cad(#[from] CadError),
}

impl Trouble {
    fn text(&self, language: Language) -> String {
        match self {
            Self::Attribute(AttributeError::Nabs(error)) | Self::Nabs(error) => {
                error.text(language)
            }
            Self::Cad(error) => explain(error, language),
            other => other.to_string(),
        }
    }
}

fn numbers(parts: &[Known]) -> impl Iterator<Item = &str> {
    let skus = parts.iter().map(|part| part.sku.as_str());
    skus.filter(|sku| !sku.is_empty())
}

/// Every article number in the design once, the design itself included, and every single part
/// without a number.
fn parts(assembly: &Assembly) -> Vec<Known> {
    fn walk(part: &Part, top: bool, found: &mut BTreeMap<String, Known>) {
        let sku = part.number.as_deref().map(article_number);
        let sku = sku.unwrap_or_default();
        let made = top || !part.parts.is_empty();
        if !sku.is_empty() || !made {
            let key = if sku.is_empty() {
                format!("?{}", part.component)
            } else {
                sku.clone()
            };
            let known = found.entry(key.clone()).or_default();
            if known.key.is_empty() {
                known.name.clone_from(&part.name);
            }
            known.key = key;
            known.sku = sku;
            known.made |= made;
            if !known.components.contains(&part.component) {
                known.components.push(part.component.clone());
            }
            for (name, value) in &part.properties {
                let entry = known.properties.entry(name.clone());
                entry.or_insert_with(|| value.clone());
            }
        }
        let inside = part.parts.iter();
        inside.for_each(|inner| walk(inner, false, found));
    }
    let mut found = BTreeMap::new();
    walk(&assembly.top, true, &mut found);
    found.into_values().collect()
}

/// Rows of a table on the panel.
struct Table<'a> {
    cells: &'a mut Map<String, Value>,
    name: &'static str,
    rows: usize,
}

impl Table<'_> {
    fn row(&mut self, id: &str, values: &[(&str, &str)]) {
        let start = format!("/{}/{}", self.name, self.rows);
        self.cells.insert(format!("{start}/id"), json!(id));
        for (column, value) in values {
            self.cells.insert(format!("{start}/{column}"), json!(value));
        }
        self.rows += 1;
    }

    fn fact(&mut self, what: &str, value: &str) {
        for (line, text) in lines(value, NARROW).into_iter().enumerate() {
            let what = if line == 0 { what } else { "" };
            let id = format!("{}-{line}", self.rows);
            self.row(&id, &[("what", what), ("value", &text)]);
        }
    }
}

fn nameless(part: &Known, component: &str) -> bool {
    part.sku.is_empty() && part.components.iter().any(|known| known == component)
}

fn name_of(part: &Known) -> &str {
    if part.sku.is_empty() {
        &part.name
    } else {
        &part.sku
    }
}

/// The first of many.
fn some(skus: &[String]) -> String {
    match skus {
        [] => String::new(),
        [only] => only.clone(),
        [first, more @ ..] => format!("{first} +{}", more.len()),
    }
}

/// `2027-01-20` as people write it here.
fn date(day: &str, language: Language) -> String {
    match (language, day.split('-').collect::<Vec<_>>().as_slice()) {
        (Language::De, [year, month, day]) => format!("{day}.{month}.{year}"),
        _ => day.to_owned(),
    }
}

fn leaving(why: Leaving, language: Language) -> &'static str {
    match why {
        Leaving::PhaseOut => language.pick("läuft aus", "is being phased out"),
        Leaving::Obsolete => language.pick("ist veraltet", "is obsolete"),
        Leaving::Blocked => language.pick("ist gesperrt", "is blocked"),
    }
}

fn caution(warning: &Warning, language: Language) -> String {
    let why = leaving(warning.why, language);
    let instead = match &warning.successor {
        Some(found) => format!("{} {}", language.pick("Ersatz:", "take"), found.sku),
        None if warning.hidden => language
            .pick("der Ersatz steht in NABS", "NABS has a replacement")
            .to_owned(),
        None => language.pick("kein Ersatz", "no replacement").to_owned(),
    };
    format!("{why}, {instead}")
}

fn short_price(price: &str, language: Language) -> String {
    let price = price.replace(" / 1 EA", "").replace(" / 1 M", "/m");
    number(&price, language)
}

/// A number as people write it here.
fn number(text: &str, language: Language) -> String {
    match language {
        Language::De => text.replace('.', ","),
        Language::En => text.to_owned(),
    }
}

/// A table on the panel cuts long texts off.
fn lines(text: &str, width: usize) -> Vec<String> {
    let mut lines = vec![String::new()];
    for word in text.split_whitespace() {
        let full = lines.last().is_some_and(|line| {
            !line.is_empty() && line.chars().count() + word.chars().count() >= width
        });
        if full {
            lines.push(String::new());
        }
        if let Some(line) = lines.last_mut() {
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
        }
    }
    lines
}

impl View {
    fn cells(&self, market: &Market, catalog: &Catalog, language: Language) -> Map<String, Value> {
        let say = |de: &'static str, en: &'static str| language.pick(de, en);
        let mut cells = Map::new();
        let Some(plan) = &self.plan else {
            return cells;
        };
        let costs = market.costs(plan, self.report.as_ref());
        self.summary(&mut cells, plan, &costs, market, language);

        let mut table = Table {
            cells: &mut cells,
            name: "parts",
            rows: 0,
        };
        for part in self.parts.iter().filter(|part| part.sku.is_empty()) {
            let none = say("ohne Nr.", "no number");
            table.row(&part.key, &[("sku", &part.name), ("price", none)]);
        }
        let warned = |sku: &str| market.facts(sku).is_some_and(|f| f.warning.is_some());
        let mut lines: Vec<_> = costs.lines.iter().collect();
        // What a person has to look at stands on top.
        lines.sort_by_key(|line| !warned(&line.need.sku));
        for line in lines {
            let price = match &line.price {
                Some(price) => short_price(price, language),
                None if line.new => say("neu", "new").to_owned(),
                None => say("kein Preis", "no price").to_owned(),
            };
            let unit = language.unit(line.need.unit);
            let free = match &line.stock {
                _ if costs.stock_unknown => "?".to_owned(),
                Some(stock) => stock.available.to_string(),
                None => "0".to_owned(),
            };
            let mark = match line.short {
                _ if warned(&line.need.sku) => "⚠ ",
                true => "✗ ",
                false => "",
            };
            let amounts = format!("{mark}{free} / {}", line.need.quantity);
            let stock = format!("{} {unit}", number(&amounts, language));
            let sku = &line.need.sku;
            table.row(sku, &[("sku", sku), ("price", &price), ("stock", &stock)]);
        }
        // Put together here, so nothing to buy; their attributes count all the same.
        for (sku, item) in plan.assemblies() {
            let total = number(&item.total.to_string(), language);
            let needed = format!("– / {total} {}", language.unit(item.unit));
            let made = say("Baugruppe", "assembly");
            table.row(sku, &[("sku", sku), ("price", made), ("stock", &needed)]);
        }

        let picked = self.picked.as_deref();
        if let Some(part) = picked.and_then(|sku| self.parts.iter().find(|p| p.key == sku)) {
            self.article(&mut cells, part, &costs, market, catalog, language);
            self.instead(&mut cells, part, market, language);
        }
        cells
    }

    fn summary(
        &self,
        cells: &mut Map<String, Value>,
        plan: &Plan,
        costs: &Costs,
        market: &Market,
        language: Language,
    ) {
        let say = |de: &'static str, en: &'static str| language.pick(de, en);
        let mut table = Table {
            cells,
            name: "summary",
            rows: 0,
        };
        let total = match &costs.total {
            _ if costs.withheld => say("nicht sichtbar", "not visible").to_owned(),
            Some(total) => {
                let amount = number(&total.amount(), language);
                format!("{amount} {}", total.currency().as_str())
            }
            None if costs.draft_in_work => say("Entwurf in Arbeit", "draft in work").to_owned(),
            None => say("unvollständig", "incomplete").to_owned(),
        };
        table.fact(say("Material je Stück", "Material per piece"), &total);
        if let Some(delivery) = &self.delivery {
            let day = delivery.day.as_deref().map(|day| date(day, language));
            let (what, value) = match day {
                // A part without a usable number was not asked about.
                Some(day) if delivery.undated.is_empty() && !plan.blocked() => {
                    (say("Alles da am", "All there on"), day)
                }
                Some(day) => {
                    let from = say("ab", "from");
                    (say("Alles da", "All there"), format!("{from} {day}"))
                }
                None => (say("Alles da", "All there"), say("offen", "open").into()),
            };
            table.fact(what, &value);
            if !delivery.last.is_empty() {
                table.fact(say("Zuletzt kommt", "Last to come"), &some(&delivery.last));
            }
            if !delivery.undated.is_empty() {
                table.fact(say("Ohne Termin", "No date"), &some(&delivery.undated));
            }
        } else if let Some(days) = costs.longest_delivery_days {
            let text = format!("{days} {}", say("Tage", "days"));
            table.fact(say("Längste Lieferzeit", "Longest delivery"), &text);
        }
        let short = costs.lines.iter().filter(|line| line.short).count();
        if !costs.stock_unknown {
            let of = say("von", "of");
            let text = format!("{short} {of} {}", costs.lines.len());
            table.fact(say("Teile fehlen", "Parts short"), &text);
        }
        // What a person did or has to do; otherwise that everything is in order.
        let mut notes: Vec<String> = self.notice.iter().chain(&self.trouble).cloned().collect();
        let open = plan.issues.iter().filter(|issue| issue.blocks());
        notes.extend(open.take(2).map(|issue| match issue {
            Issue::NoNumber { component } if self.parts.iter().any(|p| nameless(p, component)) => {
                format!("{component} {}", say("ohne Nummer", "has no number"))
            }
            other => other.text(language),
        }));
        let warned = self.parts.iter().filter_map(|part| {
            let warning = market.facts(&part.sku)?.warning.as_ref()?;
            Some(format!("⚠ {} {}", part.sku, leaving(warning.why, language)))
        });
        notes.extend(warned.take(2));
        if notes.is_empty() {
            notes.push(say("Mit NABS verbunden", "Connected to NABS").to_owned());
        }
        let mut table = Table {
            cells,
            name: "notes",
            rows: 0,
        };
        for line in notes.iter().flat_map(|note| lines(note, WIDE)) {
            let id = table.rows.to_string();
            table.row(&id, &[("text", &line)]);
        }
    }

    /// What NABS already has for the part a person picked.
    fn instead(
        &self,
        cells: &mut Map<String, Value>,
        part: &Known,
        market: &Market,
        language: Language,
    ) {
        let say = |de: &'static str, en: &'static str| language.pick(de, en);
        let price = |facts: Option<&Facts>| match facts.and_then(|f| f.price.as_deref()) {
            Some(price) => short_price(price, language),
            None => say("kein Preis", "no price").to_owned(),
        };
        let free = |facts: Option<&Facts>| match facts {
            Some(facts) if !facts.stock_unknown => {
                let free = facts.stock.as_ref().map(|s| s.available.to_string());
                number(&free.unwrap_or_else(|| "0".into()), language)
            }
            _ => "?".to_owned(),
        };
        let mut table = Table {
            cells,
            name: "instead",
            rows: 0,
        };
        let what = match part.sku.as_str() {
            "" => say("ohne Nummer", "no number"),
            sku => sku,
        };
        table.fact(what, &part.name);
        let warning = market.facts(&part.sku).and_then(|f| f.warning.as_ref());
        if let Some(warning) = warning {
            table.fact("⚠", &caution(warning, language));
        }
        if part.made {
            let text = say("im Modell zusammengebaut", "put together in the model");
            table.fact(say("Ersatz", "Instead"), text);
        } else if self.offers.is_empty() {
            let text = say("nichts Ähnliches in NABS", "nothing similar in NABS");
            table.fact(say("Ersatz", "Instead"), text);
        }
        let successor = warning.and_then(|warning| warning.successor.as_ref());
        let mut table = Table {
            cells,
            name: "offers",
            rows: 0,
        };
        for found in &self.offers {
            let facts = market.facts(&found.sku);
            let mark = match successor {
                Some(successor) if successor.sku == found.sku => "★ ",
                _ => "",
            };
            let offer = format!("{}, {} {}", price(facts), free(facts), say("frei", "free"));
            let sku = format!("{mark}{}", found.sku);
            table.row(
                &format!("|{}", found.sku),
                &[("sku", &sku), ("offer", &offer)],
            );
            for (line, name) in lines(&found.name, NARROW).iter().enumerate() {
                let id = format!("{line}|{}", found.sku);
                table.row(&id, &[("sku", ""), ("offer", name)]);
            }
        }
    }

    /// The article a person picked, and its attributes on both sides.
    fn article(
        &self,
        cells: &mut Map<String, Value>,
        part: &Known,
        costs: &Costs,
        market: &Market,
        catalog: &Catalog,
        language: Language,
    ) {
        let say = |de: &'static str, en: &'static str| language.pick(de, en);
        let mut table = Table {
            cells,
            name: "article",
            rows: 0,
        };
        table.fact(
            name_of(part),
            match market.facts(&part.sku).and_then(|f| f.article.as_ref()) {
                Some(article) => &article.name,
                None => say("noch nicht in NABS", "not in NABS yet"),
            },
        );
        if let Some(line) = costs.lines.iter().find(|line| line.need.sku == part.sku) {
            if let Some(supplier) = &line.supplier {
                table.fact(say("Lieferant", "Supplier"), supplier);
            }
            if let Some(days) = line.delivery_days {
                let text = format!("{days} {}", say("Tage", "days"));
                table.fact(say("Lieferzeit", "Delivery"), &text);
            }
            if let Some(stock) = &line.stock {
                let mut text = format!(
                    "{} {}, {} {}, {} {}",
                    stock.available,
                    say("frei", "free"),
                    stock.reserved,
                    say("reserviert", "reserved"),
                    stock.on_order,
                    say("bestellt", "ordered"),
                );
                if let Some(day) = &stock.expected {
                    text = format!("{text} ({day})");
                }
                table.fact(say("Bestand", "Stock"), &text);
            }
        }
        let mut table = Table {
            cells,
            name: "attributes",
            rows: 0,
        };
        let sheet = Sheet::new(catalog, &part.properties, &self.stored, language);
        for row in sheet.rows() {
            let cad = row.cad.as_deref().unwrap_or_default();
            let id = json!({
                "sku": part.key,
                "name": row.name,
                "value": row.cad.as_deref().or(row.nabs.as_deref()).unwrap_or_default(),
                "allowed": row.hint,
            });
            table.row(
                &id.to_string(),
                &[
                    ("name", &format!("{}{}", row.standing.mark(), row.name)),
                    ("cad", cad),
                    ("nabs", row.nabs.as_deref().unwrap_or_default()),
                ],
            );
        }
    }
}
