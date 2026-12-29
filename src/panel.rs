//! What the panel inside SolidCraft shows, and what its buttons do. It follows the open design:
//! prices, stock and attributes change with every part a person adds.
use crate::{
    attributes::{Assignment, AttributeError, Catalog, Sheet},
    cad::{Assembly, Part},
    costs::{Costs, Market},
    live::{Live, Panel, clicks},
    mapping::{Plan, article_number},
    nabs::{Nabs, NabsError},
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
    /// The article a person picked, by number.
    picked: Option<String>,
    stored: Assignment,
    /// What the last click did; gone a little later.
    notice: Option<String>,
    /// Why NABS did not answer; gone when it does.
    trouble: Option<String>,
}

/// An article number with the components that carry it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Known {
    sku: String,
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
            market.ask(self.nabs, self.view.parts.iter().map(|p| p.sku.as_str()))?;
            self.market = market;
            self.catalog = Catalog::load(self.nabs)?;
        }
        let skus = self.view.parts.iter().map(|part| part.sku.as_str());
        self.market.ask(self.nabs, skus)?;
        if news && let Some(sku) = self.view.picked.clone() {
            self.view.stored = self.stored(&sku)?;
        }
        if news || changed {
            self.view.report = None;
            if let Some(plan) = self.view.plan.as_ref().filter(|plan| !plan.blocked()) {
                self.view.report = Some(preview(self.nabs, plan)?);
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
        let say = |de: &str, en: &str| Some(self.language.pick(de, en).to_owned());
        // The form belongs to the article it was opened for, the buttons to the one on the panel.
        let sku = match action {
            "value" => form["sku"].as_str(),
            _ => self.view.picked.as_deref(),
        };
        // What the design holds now, not what it held when the panel was drawn.
        let now = parts(&self.live.read()?);
        let Some(part) = sku.and_then(|sku| now.iter().find(|part| part.sku == sku)) else {
            self.view.notice = say("Zuerst einen Artikel anklicken.", "Pick an article first.");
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
            _ => {}
        }
        Ok(Done::Nothing)
    }

    fn pick(&mut self, sku: &str) {
        match self.stored(sku) {
            Ok(stored) => {
                self.view.stored = stored;
                self.view.picked = Some(sku.to_owned());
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

/// Every article number in the design once, the design itself included.
fn parts(assembly: &Assembly) -> Vec<Known> {
    fn walk(part: &Part, found: &mut BTreeMap<String, Known>) {
        let sku = part.number.as_deref().map(article_number);
        if let Some(sku) = sku.filter(|sku| !sku.is_empty()) {
            let known = found.entry(sku.clone()).or_default();
            known.sku = sku;
            if !known.components.contains(&part.component) {
                known.components.push(part.component.clone());
            }
            for (name, value) in &part.properties {
                let entry = known.properties.entry(name.clone());
                entry.or_insert_with(|| value.clone());
            }
        }
        part.parts.iter().for_each(|inner| walk(inner, found));
    }
    let mut found = BTreeMap::new();
    walk(&assembly.top, &mut found);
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
        self.summary(&mut cells, plan, &costs, language);

        let mut table = Table {
            cells: &mut cells,
            name: "parts",
            rows: 0,
        };
        for line in &costs.lines {
            let price = match &line.price {
                Some(price) => {
                    let price = price.replace(" / 1 EA", "").replace(" / 1 M", "/m");
                    number(&price, language)
                }
                None if line.new => say("neu", "new").to_owned(),
                None => say("kein Preis", "no price").to_owned(),
            };
            let unit = language.unit(line.need.unit);
            let free = match &line.stock {
                _ if costs.stock_unknown => "?".to_owned(),
                Some(stock) => stock.available.to_string(),
                None => "0".to_owned(),
            };
            let mark = if line.short { "✗ " } else { "" };
            let amounts = format!("{mark}{free} / {}", line.need.quantity);
            let stock = format!("{} {unit}", number(&amounts, language));
            table.row(
                &line.need.sku,
                &[
                    ("sku", &line.need.sku),
                    ("price", &price),
                    ("stock", &stock),
                ],
            );
        }
        // Put together here, so nothing to buy; their attributes count all the same.
        for (sku, item) in plan.assemblies() {
            let total = number(&item.total.to_string(), language);
            let needed = format!("– / {total} {}", language.unit(item.unit));
            let made = say("Baugruppe", "assembly");
            table.row(sku, &[("sku", sku), ("price", made), ("stock", &needed)]);
        }

        let picked = self.picked.as_deref();
        if let Some(part) = picked.and_then(|sku| self.parts.iter().find(|p| p.sku == sku)) {
            self.article(&mut cells, part, &costs, market, catalog, language);
        }
        cells
    }

    fn summary(
        &self,
        cells: &mut Map<String, Value>,
        plan: &Plan,
        costs: &Costs,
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
        let short = costs.lines.iter().filter(|line| line.short).count();
        if !costs.stock_unknown {
            let of = say("von", "of");
            let text = format!("{short} {of} {}", costs.lines.len());
            table.fact(say("Teile fehlen", "Parts short"), &text);
        }
        if let Some(days) = costs.longest_delivery_days {
            let text = format!("{days} {}", say("Tage", "days"));
            table.fact(say("Längste Lieferzeit", "Longest delivery"), &text);
        }
        // What a person did or has to do; otherwise that everything is in order.
        let mut notes: Vec<String> = self.notice.iter().chain(&self.trouble).cloned().collect();
        let open = plan.issues.iter().filter(|issue| issue.blocks());
        notes.extend(open.take(2).map(|issue| issue.text(language)));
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
            &part.sku,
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
                "sku": part.sku,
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
