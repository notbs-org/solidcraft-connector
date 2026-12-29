//! From engineering data to the BOM import of NABS: article numbers, quantities, and what a
//! person has to settle first. Knows no CAD system and calls nothing.
use crate::{
    cad::{Amount, Assembly, Part},
    text::Language,
};
use nabs_values::Decimal;
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};

const MAX_SKU: usize = 32;
const MAX_NAME: usize = 120;

/// One line of the structure as NABS will see it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Item {
    /// Missing when the part has no usable part number.
    pub sku: Option<String>,
    pub name: String,
    pub component: String,
    pub revision: Option<String>,
    pub drawing_number: Option<String>,
    pub material: Option<String>,
    pub finish: Option<String>,
    /// One piece, or one metre where `unit` is M. An assembly has one only when all its parts do.
    pub mass_g: Option<f64>,
    pub bought: bool,
    /// For one piece of the assembly above.
    pub quantity: Decimal,
    pub unit: &'static str,
    /// For one piece of the top assembly, at this place.
    pub total: Decimal,
    pub items: Vec<Item>,
}

/// What a person should know; a blocking one must be settled in the CAD system first.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum Issue {
    NoNumber {
        component: String,
    },
    NumberTooLong {
        component: String,
        number: String,
    },
    SameArticleNumber {
        sku: String,
        numbers: Vec<String>,
    },
    DifferentParts {
        sku: String,
        components: Vec<String>,
        differs: Differs,
    },
    UnknownQuantity {
        component: String,
        reason: String,
    },
    NoParts,
    /// All part numbers NABS writes another way, each with its article number.
    Rewritten {
        numbers: Vec<(String, String)>,
    },
    TwoNames {
        sku: String,
        used: String,
        other: String,
    },
    ShortenedName {
        sku: String,
    },
    /// Parts of unknown weight; the assemblies around them have none either.
    NoWeight {
        skus: Vec<String>,
    },
    Cad {
        detail: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Differs {
    Contents,
    Mass,
    Revision,
    Unit,
}

impl Issue {
    pub fn blocks(&self) -> bool {
        !matches!(
            self,
            Self::Rewritten { .. }
                | Self::TwoNames { .. }
                | Self::ShortenedName { .. }
                | Self::NoWeight { .. }
                | Self::Cad { .. }
        )
    }

    pub fn text(&self, language: Language) -> String {
        let de = language == Language::De;
        match self {
            Self::NoNumber { component } if de => format!(
                "„{component}“ hat keine Teilenummer. Einen Artikel zuordnen oder in SolidCraft eine Teilenummer eintragen."
            ),
            Self::NoNumber { component } => format!(
                "\"{component}\" has no part number. Assign an article, or enter a part number in SolidCraft."
            ),
            Self::NumberTooLong { component, number } if de => format!(
                "Die Teilenummer „{number}“ von „{component}“ ist länger als {MAX_SKU} Zeichen. Einen Artikel zuordnen."
            ),
            Self::NumberTooLong { component, number } => format!(
                "The part number \"{number}\" of \"{component}\" is longer than {MAX_SKU} characters. Assign an article."
            ),
            Self::SameArticleNumber { sku, numbers } => {
                let numbers = numbers.join(", ");
                if de {
                    format!(
                        "Die Teilenummern {numbers} ergeben alle die Artikelnummer {sku}. Eine davon ändern."
                    )
                } else {
                    format!(
                        "The part numbers {numbers} all become the article number {sku}. Change one of them."
                    )
                }
            }
            Self::DifferentParts {
                sku,
                components,
                differs,
            } => {
                let components = components.join(", ");
                let what = match differs {
                    Differs::Contents => language.pick("der Inhalt", "contents"),
                    Differs::Mass => language.pick("die Masse", "mass"),
                    Differs::Revision => language.pick("die Revision", "revision"),
                    Differs::Unit => language.pick("die Einheit", "unit"),
                };
                if de {
                    format!(
                        "{sku} steht an verschiedenen Teilen ({components}): {what} ist nicht gleich. Jedes braucht seine eigene Teilenummer."
                    )
                } else {
                    format!(
                        "{sku} is on different parts ({components}): they differ in {what}. Each needs its own part number."
                    )
                }
            }
            Self::UnknownQuantity { component, reason } if de => format!(
                "Die Menge von „{component}“ ist nicht bestimmbar ({reason}). Die Stücklistenmenge in SolidCraft prüfen."
            ),
            Self::UnknownQuantity { component, reason } => format!(
                "The quantity of \"{component}\" cannot be worked out ({reason}). Check its bill of materials quantity in SolidCraft."
            ),
            Self::NoParts => language
                .pick(
                    "Die Konstruktion enthält keine Bauteile, die in einer Stückliste zählen.",
                    "The design has no parts that count in a bill of materials.",
                )
                .to_owned(),
            Self::Rewritten { numbers } => {
                let list: Vec<_> = numbers
                    .iter()
                    .map(|(number, sku)| format!("{number} → {sku}"))
                    .collect();
                let start = language.pick(
                    "NABS kennt nur Großbuchstaben, Ziffern und Bindestriche",
                    "NABS has only capitals, digits and hyphens",
                );
                format!("{start}: {}", list.join(", "))
            }
            Self::TwoNames { sku, used, other } if de => {
                format!("{sku} hat zwei Bezeichnungen. Übertragen wird „{used}“, nicht „{other}“.")
            }
            Self::TwoNames { sku, used, other } => {
                format!("{sku} has two names. \"{used}\" is sent, not \"{other}\".")
            }
            Self::ShortenedName { sku } if de => {
                format!("Die Bezeichnung von {sku} wird auf {MAX_NAME} Zeichen gekürzt.")
            }
            Self::ShortenedName { sku } => {
                format!("The name of {sku} is cut to {MAX_NAME} characters.")
            }
            Self::NoWeight { skus } => {
                let start = language.pick(
                    "Ohne Gewicht, weil in SolidCraft Körper oder Material fehlen",
                    "No weight, because a body or material is missing in SolidCraft",
                );
                let end = language.pick(
                    "Auch die Baugruppen darüber werden ohne Gewicht übertragen.",
                    "The assemblies above them are sent without one too.",
                );
                format!("{start}: {}. {end}", skus.join(", "))
            }
            Self::Cad { detail } => format!("SolidCraft: {detail}"),
        }
    }
}

/// How much of one article a whole assembly takes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Need {
    pub sku: String,
    pub name: String,
    pub quantity: Decimal,
    pub unit: &'static str,
    pub bought: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Plan {
    pub file: String,
    pub top: Item,
    pub issues: Vec<Issue>,
}

/// A part number as an article number: capitals, digits and hyphens. `ISO 4762 M6x20` becomes
/// `ISO-4762-M6X20`. The same number always gives the same result.
pub fn article_number(number: &str) -> String {
    let mut sku = String::new();
    let mut gap = false;
    for letter in number.trim().chars() {
        let replaced = match letter {
            'ä' | 'Ä' => "AE",
            'ö' | 'Ö' => "OE",
            'ü' | 'Ü' => "UE",
            'ß' | 'ẞ' => "SS",
            'ø' | 'Ø' => "D",
            '×' => "X",
            _ => "",
        };
        if letter.is_ascii_alphanumeric() || !replaced.is_empty() {
            if gap && !sku.is_empty() {
                sku.push('-');
            }
            gap = false;
            if replaced.is_empty() {
                sku.push(letter.to_ascii_uppercase());
            } else {
                sku.push_str(replaced);
            }
        } else {
            gap = true;
        }
    }
    sku
}

/// One line of printable text.
fn printable(text: &str) -> String {
    let spaced: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    spaced.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn times(amount: &Decimal, pieces: &Decimal) -> Option<Decimal> {
    let units = amount.units().checked_mul(pieces.units())?;
    Decimal::new(units, amount.scale() + pieces.scale()).ok()
}

/// What the first part with an article number looked like; every further one must agree.
struct Known {
    item: Item,
    number: String,
}

#[derive(Default)]
struct Reader {
    known: BTreeMap<String, Known>,
    rewritten: BTreeMap<String, String>,
    weightless: BTreeSet<String>,
    issues: Vec<Issue>,
}

impl Reader {
    fn tell(&mut self, issue: Issue) {
        if !self.issues.contains(&issue) {
            self.issues.push(issue);
        }
    }

    fn sku(&mut self, part: &Part) -> Option<String> {
        let number = part.number.as_deref().map(str::trim).unwrap_or_default();
        let sku = article_number(number);
        if sku.is_empty() {
            self.tell(Issue::NoNumber {
                component: part.component.clone(),
            });
            return None;
        }
        if sku.len() > MAX_SKU {
            self.tell(Issue::NumberTooLong {
                component: part.component.clone(),
                number: number.to_owned(),
            });
            return None;
        }
        if sku != number {
            self.rewritten.insert(number.to_owned(), sku.clone());
        }
        Some(sku)
    }

    fn item(&mut self, part: &Part, above: &Decimal) -> Item {
        let sku = self.sku(part);
        let (quantity, unit) = match &part.amount {
            Amount::Pieces(pieces) => (Decimal::new(i128::from(*pieces), 0), "EA"),
            Amount::Millimetres(length) => (Decimal::new(i128::from(*length), 3), "M"),
            Amount::Unknown(reason) => {
                self.tell(Issue::UnknownQuantity {
                    component: part.component.clone(),
                    reason: reason.clone(),
                });
                (Ok(Decimal::ZERO), "EA")
            }
        };
        let mut checked = |value: Option<Decimal>| {
            value.unwrap_or_else(|| {
                self.tell(Issue::UnknownQuantity {
                    component: part.component.clone(),
                    reason: "too large".into(),
                });
                Decimal::ZERO
            })
        };
        let quantity = checked(quantity.ok());
        let total = checked(times(&quantity, above));
        let name = printable(&part.name);
        let short: String = name.chars().take(MAX_NAME).collect();
        let short = short.trim_end().to_owned();
        if let Some(sku) = &sku
            && short != name
        {
            self.tell(Issue::ShortenedName { sku: sku.clone() });
        }
        let mut item = Item {
            sku,
            name: short,
            component: part.component.clone(),
            revision: part.revision.clone(),
            drawing_number: part.drawing_number.clone(),
            material: part.material.clone(),
            finish: part.finish.clone(),
            mass_g: part.mass_g,
            bought: part.bought,
            quantity,
            unit,
            total,
            items: Vec::new(),
        };
        for part in &part.parts {
            let inner = self.item(part, &total);
            add(&mut item.items, inner);
        }
        // Without the weight of every part, the sum would be too low.
        if item.items.iter().any(|inner| inner.mass_g.is_none()) {
            item.mass_g = None;
        }
        self.agree(part, &mut item);
        if let Some(sku) = &item.sku
            && item.mass_g.is_none()
            && item.items.is_empty()
        {
            self.weightless.insert(sku.clone());
        }
        item
    }

    /// One article number means one part. NABS would add up two parts that only share it.
    fn agree(&mut self, part: &Part, item: &mut Item) {
        let Some(sku) = item.sku.clone() else { return };
        let number = part.number.clone().unwrap_or_default().trim().to_owned();
        let Some(known) = self.known.get(&sku) else {
            self.known.insert(
                sku,
                Known {
                    item: item.clone(),
                    number,
                },
            );
            return;
        };
        let first = &known.item;
        let mut found = Vec::new();
        if known.number != number {
            found.push(Issue::SameArticleNumber {
                sku: sku.clone(),
                numbers: vec![known.number.clone(), number],
            });
        } else if let Some(differs) = differs(first, item) {
            found.push(Issue::DifferentParts {
                sku: sku.clone(),
                components: vec![first.component.clone(), item.component.clone()],
                differs,
            });
        } else if first.name != item.name {
            found.push(Issue::TwoNames {
                sku: sku.clone(),
                used: first.name.clone(),
                other: item.name.clone(),
            });
            item.name.clone_from(&first.name);
        }
        // One article, one weight, also where two models differ in the last digits.
        item.mass_g = first.mass_g;
        for issue in found {
            self.tell(issue);
        }
    }
}

fn differs(a: &Item, b: &Item) -> Option<Differs> {
    if contents(a) != contents(b) {
        return Some(Differs::Contents);
    }
    if a.unit != b.unit {
        return Some(Differs::Unit);
    }
    if a.revision != b.revision {
        return Some(Differs::Revision);
    }
    match (a.mass_g, b.mass_g) {
        // The same part modelled twice may differ in the last digits.
        (Some(x), Some(y)) if (x - y).abs() > 0.001 * x.abs().max(y.abs()) => Some(Differs::Mass),
        _ => None,
    }
}

/// One line per article in an assembly: the same screw modelled twice is one line.
fn add(items: &mut Vec<Item>, inner: Item) {
    let same = items
        .iter_mut()
        .find(|item| item.sku.is_some() && item.sku == inner.sku && item.unit == inner.unit);
    if let Some(item) = same
        && let Ok(quantity) = item.quantity.checked_add(&inner.quantity)
        && let Ok(total) = item.total.checked_add(&inner.total)
    {
        item.quantity = quantity;
        item.total = total;
    } else {
        items.push(inner);
    }
}

/// The articles directly inside, added up.
pub fn contents(item: &Item) -> BTreeMap<String, Decimal> {
    let mut lines: BTreeMap<String, Decimal> = BTreeMap::new();
    for inner in &item.items {
        let key = inner.sku.clone().unwrap_or_else(|| inner.component.clone());
        let line = lines.entry(key).or_insert(Decimal::ZERO);
        *line = line.checked_add(&inner.quantity).unwrap_or(*line);
    }
    lines
}

impl Plan {
    pub fn of(assembly: &Assembly) -> Self {
        let mut reader = Reader::default();
        for warning in &assembly.warnings {
            reader.tell(Issue::Cad {
                detail: warning.clone(),
            });
        }
        let one = Decimal::new(1, 0).unwrap_or(Decimal::ZERO);
        let top = reader.item(&assembly.top, &one);
        if top.items.is_empty() {
            reader.tell(Issue::NoParts);
        }
        if !reader.rewritten.is_empty() {
            reader.issues.push(Issue::Rewritten {
                numbers: reader.rewritten.into_iter().collect(),
            });
        }
        if !reader.weightless.is_empty() && !top.items.is_empty() {
            reader.issues.push(Issue::NoWeight {
                skus: reader.weightless.into_iter().collect(),
            });
        }
        // What must be settled comes first.
        reader.issues.sort_by_key(|issue| !issue.blocks());
        Self {
            file: assembly.file.clone(),
            top,
            issues: reader.issues,
        }
    }

    pub fn blocked(&self) -> bool {
        self.issues.iter().any(Issue::blocks)
    }

    /// The body of `POST /v1/manufacturing/boms:import`; `None` while something blocks it.
    /// Prices and suppliers are never sent: they belong to NABS.
    pub fn import(&self) -> Option<Value> {
        if self.blocked() {
            return None;
        }
        let mut body = node(&self.top)?;
        body.remove("quantity");
        body.remove("unit");
        Some(Value::Object(body))
    }

    /// Every assembly once, by article number.
    pub fn assemblies(&self) -> BTreeMap<&str, &Item> {
        fn walk<'a>(item: &'a Item, found: &mut BTreeMap<&'a str, &'a Item>) {
            if let (Some(sku), false) = (&item.sku, item.items.is_empty()) {
                found.entry(sku).or_insert(item);
            }
            item.items.iter().for_each(|inner| walk(inner, found));
        }
        let mut found = BTreeMap::new();
        walk(&self.top, &mut found);
        found
    }

    /// Everything that is not put together from other parts, added up over the whole assembly.
    pub fn needs(&self) -> Vec<Need> {
        fn walk(item: &Item, found: &mut BTreeMap<String, Need>) {
            if !item.items.is_empty() {
                item.items.iter().for_each(|inner| walk(inner, found));
            } else if let Some(sku) = &item.sku {
                found
                    .entry(sku.clone())
                    .and_modify(|need| {
                        if let Ok(sum) = need.quantity.checked_add(&item.total) {
                            need.quantity = sum;
                        }
                    })
                    .or_insert_with(|| Need {
                        sku: sku.clone(),
                        name: item.name.clone(),
                        quantity: item.total,
                        unit: item.unit,
                        bought: item.bought,
                    });
            }
        }
        let mut found = BTreeMap::new();
        self.top
            .items
            .iter()
            .for_each(|item| walk(item, &mut found));
        found.into_values().collect()
    }
}

impl Item {
    /// In kilograms to the gram, as NABS keeps it; missing when that would be nothing.
    fn net_weight(&self) -> Option<Decimal> {
        let grams = self.mass_g?.round();
        if !(1.0..=1e9).contains(&grams) {
            return None;
        }
        #[allow(clippy::cast_possible_truncation)]
        Decimal::new(grams as i128, 3).ok()
    }
}

fn node(item: &Item) -> Option<Map<String, Value>> {
    let mut fields = Map::new();
    fields.insert("sku".into(), json!(item.sku.as_ref()?));
    fields.insert("name".into(), json!(item.name));
    fields.insert("quantity".into(), json!(item.quantity));
    fields.insert("unit".into(), json!(item.unit));
    for (key, value) in [
        ("drawing_number", &item.drawing_number),
        ("cad_revision", &item.revision),
    ] {
        if let Some(value) = value {
            fields.insert(key.into(), json!(value));
        }
    }
    if let Some(weight) = item.net_weight() {
        fields.insert("net_weight_kg".into(), json!(weight));
    }
    if !item.items.is_empty() {
        let inner = item
            .items
            .iter()
            .map(|item| node(item).map(Value::Object))
            .collect::<Option<Vec<_>>>()?;
        fields.insert("components".into(), Value::Array(inner));
    }
    Some(fields)
}
