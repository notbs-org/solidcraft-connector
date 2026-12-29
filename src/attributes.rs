//! The attributes of an article, kept in the design and in NABS. NABS says which ones an article
//! class has and what fits; in the design they are free properties with the same names. Nothing is
//! copied by itself: a person sees both values and says which way.
use crate::{
    nabs::{Body, Nabs, NabsError, escape},
    text::Language,
};
use nabs_values::Decimal;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use ureq::http::Method;

/// The property that names the article class, in either language.
pub const CLASS: [&str; 2] = ["Klasse", "Class"];

type Result<T> = std::result::Result<T, NabsError>;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Constraint {
    Text,
    Boolean,
    Integer {
        range: Option<Range<i64>>,
    },
    Decimal {
        unit: String,
        range: Option<Range<Decimal>>,
    },
    Enum {
        allowed_values: Vec<String>,
    },
    MultiSelect {
        allowed_ids: Vec<String>,
        max_selections: usize,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Range<T> {
    pub min: T,
    pub max: T,
}

/// A value as NABS keeps it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Nominal {
    Text { value: String },
    Enum { value: String },
    Integer { value: i64 },
    Boolean { value: bool },
    Decimal { value: String, unit: String },
    MultiSelect { values: Vec<String> },
}

#[derive(Clone, Debug)]
pub struct Attribute {
    pub id: String,
    pub name: String,
    pub required: bool,
    pub constraint: Constraint,
}

#[derive(Clone, Debug)]
pub struct Class {
    pub id: String,
    pub revision: u32,
    pub name: String,
    pub attributes: Vec<Attribute>,
}

/// All classes of the company with their attributes.
#[derive(Clone, Debug, Default)]
pub struct Catalog {
    pub classes: Vec<Class>,
}

/// What NABS keeps for one article.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Assignment {
    /// Zero while the article has no class.
    revision: u32,
    pub class: Option<(String, u32)>,
    pub values: BTreeMap<String, Nominal>,
}

#[derive(Deserialize)]
struct Slot {
    attribute_id: String,
    required: bool,
}

#[derive(Deserialize)]
struct ClassFacts {
    name: String,
    attributes: Vec<Slot>,
}

#[derive(Clone, Deserialize)]
struct Definition {
    name: String,
    constraint: Constraint,
}

/// Every page of a list.
fn all<T: DeserializeOwned>(nabs: &Nabs, path: &str) -> Result<Vec<T>> {
    #[derive(Deserialize)]
    struct Page<T> {
        items: Vec<T>,
        next_after: Option<String>,
    }
    let mut found = Vec::new();
    let mut after = String::new();
    loop {
        let page: Page<T> = nabs.get(&format!("{path}?limit=50{after}"))?;
        found.extend(page.items);
        match page.next_after {
            Some(last) => after = format!("&after={}", escape(&last)),
            None => return Ok(found),
        }
    }
}

impl Catalog {
    pub fn load(nabs: &Nabs) -> Result<Self> {
        #[derive(Deserialize)]
        struct AttributeRow {
            id: String,
            definition: Definition,
        }
        #[derive(Deserialize)]
        struct ClassRow {
            id: String,
            revision: u32,
            class: ClassFacts,
        }
        let known: BTreeMap<String, Definition> =
            all::<AttributeRow>(nabs, "/v1/classification/attributes")?
                .into_iter()
                .map(|row| (row.id, row.definition))
                .collect();
        let classes = all::<ClassRow>(nabs, "/v1/classification/classes")?
            .into_iter()
            .map(|row| Class {
                id: row.id,
                revision: row.revision,
                name: row.class.name,
                attributes: row
                    .class
                    .attributes
                    .into_iter()
                    .filter_map(|slot| {
                        let definition = known.get(&slot.attribute_id)?.clone();
                        Some(Attribute {
                            id: slot.attribute_id,
                            name: definition.name,
                            required: slot.required,
                            constraint: definition.constraint,
                        })
                    })
                    .collect(),
            })
            .collect();
        Ok(Self { classes })
    }

    fn named(&self, name: &str) -> Option<&Class> {
        let same = |class: &&Class| class.name.to_lowercase() == name.trim().to_lowercase();
        self.classes.iter().find(same)
    }
}

impl Assignment {
    pub fn load(nabs: &Nabs, article: &str) -> Result<Self> {
        let path = format!("/v1/articles/{}/classification", escape(article));
        match nabs.located::<Value>(&path) {
            Ok((body, location)) => {
                let revision = location
                    .as_deref()
                    .and_then(|place| place.rsplit('/').next()?.parse().ok())
                    .ok_or_else(|| NabsError::Answer(format!("{path}: no revision")))?;
                Self::of(revision, body)
            }
            Err(error) if error.is_missing() => Ok(Self::default()),
            Err(error) => Err(error),
        }
    }

    fn of(revision: u32, body: Value) -> Result<Self> {
        #[derive(Deserialize)]
        struct Facts {
            class_id: String,
            class_revision: u32,
            values: Vec<Entry>,
        }
        #[derive(Deserialize)]
        struct Entry {
            attribute_id: String,
            nominal: Nominal,
        }
        let facts: Facts =
            serde_json::from_value(body).map_err(|error| NabsError::Answer(error.to_string()))?;
        Ok(Self {
            revision,
            class: Some((facts.class_id, facts.class_revision)),
            values: facts
                .values
                .into_iter()
                .map(|entry| (entry.attribute_id, entry.nominal))
                .collect(),
        })
    }

    fn body(&self) -> Value {
        let (id, revision) = self.class.clone().unwrap_or_default();
        let values: Vec<Value> = self
            .values
            .iter()
            .map(|(id, nominal)| json!({ "attribute_id": id, "nominal": nominal }))
            .collect();
        json!({ "class_id": id, "class_revision": revision, "values": values })
    }

    /// Adds the next revision. Somebody else's change in the meantime is never overwritten.
    fn store(&self, nabs: &Nabs, article: &str) -> Result<()> {
        let path = format!(
            "/v1/articles/{}/classification/revisions/{}",
            escape(article),
            self.revision + 1
        );
        let body = self.body();
        match nabs.call::<Value>(&Method::PUT, &path, &Body::Json(&body), None) {
            // The first answer can get lost on the way; then what stands there is ours.
            Err(NabsError::Refused { status: 409, .. })
                if nabs
                    .get(&path)
                    .and_then(|stored| Self::of(self.revision, stored))
                    .is_ok_and(|stored| stored == *self) =>
            {
                Ok(())
            }
            other => other.map(drop),
        }
    }
}

impl Constraint {
    /// What a person typed, as NABS keeps it; nothing when it does not fit.
    pub fn parse(&self, text: &str) -> Option<Nominal> {
        let text = text.trim();
        let one_of = |known: &[String], text: &str| {
            let same = |value: &&String| value.to_lowercase() == text.to_lowercase();
            known.iter().find(same).cloned()
        };
        Some(match self {
            Self::Text => Nominal::Text {
                value: (!text.is_empty() && text.chars().count() <= 120)
                    .then(|| text.to_owned())?,
            },
            Self::Enum { allowed_values } => Nominal::Enum {
                value: one_of(allowed_values, text)?,
            },
            Self::Boolean => Nominal::Boolean {
                value: match text.to_lowercase().as_str() {
                    "ja" | "yes" | "true" => true,
                    "nein" | "no" | "false" => false,
                    _ => return None,
                },
            },
            Self::Integer { range } => {
                let value = text.parse().ok()?;
                range
                    .as_ref()
                    .is_none_or(|range| (range.min..=range.max).contains(&value))
                    .then_some(Nominal::Integer { value })?
            }
            Self::Decimal { unit, range } => {
                let end = text
                    .find(|c: char| !c.is_ascii_digit() && c != '.' && c != ',')
                    .unwrap_or(text.len());
                let (number, given) = text.split_at(end);
                // Another unit is not converted, it is wrong.
                if !given.trim().is_empty() && !given.trim().eq_ignore_ascii_case(unit) {
                    return None;
                }
                let value = canonical(number)?;
                let exact: Decimal = value.parse().ok()?;
                range
                    .as_ref()
                    .is_none_or(|range| range.min <= exact && exact <= range.max)
                    .then(|| Nominal::Decimal {
                        value,
                        unit: unit.clone(),
                    })?
            }
            Self::MultiSelect {
                allowed_ids,
                max_selections,
            } => {
                let mut values = text
                    .split(',')
                    .filter(|part| !part.trim().is_empty())
                    .map(|part| one_of(allowed_ids, part.trim()))
                    .collect::<Option<Vec<_>>>()?;
                values.sort();
                values.dedup();
                (values.len() <= *max_selections).then_some(Nominal::MultiSelect { values })?
            }
        })
    }

    /// What fits, for the person who types.
    pub fn hint(&self, language: Language) -> String {
        fn span<T: ToString>(range: Option<&Range<T>>) -> String {
            range.map_or_else(String::new, |r| {
                format!(" {}–{}", r.min.to_string(), r.max.to_string())
            })
        }
        match self {
            Self::Text => language.pick("Text", "Text").into(),
            Self::Boolean => language.pick("ja oder nein", "yes or no").into(),
            Self::Integer { range } => {
                let what = language.pick("ganze Zahl", "whole number");
                format!("{what}{}", span(range.as_ref()))
            }
            Self::Decimal { unit, range } => {
                let what = language.pick("Zahl in", "number in");
                format!("{what} {unit}{}", span(range.as_ref()))
            }
            Self::Enum { allowed_values } => allowed_values.join(", "),
            Self::MultiSelect { allowed_ids, .. } => allowed_ids.join(", "),
        }
    }
}

/// `12,50` as `12.5`. A comma is a decimal comma; both signs together are not guessed.
fn canonical(number: &str) -> Option<String> {
    let number = number.replace(',', ".");
    let (whole, cents) = number.split_once('.').unwrap_or((&number, ""));
    if whole.is_empty() || cents.contains('.') || cents.len() > 6 {
        return None;
    }
    let whole = whole.trim_start_matches('0');
    let whole = if whole.is_empty() { "0" } else { whole };
    let cents = cents.trim_end_matches('0');
    Some(if cents.is_empty() {
        whole.to_owned()
    } else {
        format!("{whole}.{cents}")
    })
}

impl Nominal {
    pub fn text(&self, language: Language) -> String {
        match self {
            Self::Text { value } | Self::Enum { value } => value.clone(),
            Self::Integer { value } => value.to_string(),
            Self::Boolean { value: true } => language.pick("ja", "yes").into(),
            Self::Boolean { value: false } => language.pick("nein", "no").into(),
            Self::Decimal { value, unit } => match language {
                Language::De => format!("{} {unit}", value.replace('.', ",")),
                Language::En => format!("{value} {unit}"),
            },
            Self::MultiSelect { values } => values.join(", "),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Standing {
    Same,
    OnlyCad,
    OnlyNabs,
    Differs,
    /// The design holds something the class does not allow.
    Unfit,
    Empty,
}

impl Standing {
    /// Before the name; where one side is empty, that says enough.
    pub fn mark(self) -> &'static str {
        match self {
            Self::Same => "✓ ",
            Self::Differs => "≠ ",
            Self::Unfit => "✗ ",
            Self::OnlyCad | Self::OnlyNabs | Self::Empty => "",
        }
    }
}

/// One attribute on both sides.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Row {
    /// The property in the design.
    pub name: String,
    pub cad: Option<String>,
    pub nabs: Option<String>,
    pub standing: Standing,
    /// What fits.
    pub hint: String,
}

/// An article on both sides.
pub struct Sheet<'a> {
    class: Option<&'a Class>,
    properties: &'a BTreeMap<String, String>,
    stored: &'a Assignment,
    catalog: &'a Catalog,
    language: Language,
}

#[derive(Debug, thiserror::Error)]
pub enum AttributeError {
    #[error(transparent)]
    Nabs(#[from] NabsError),
    /// Said to a person as it is.
    #[error("{0}")]
    Settle(String),
}

impl<'a> Sheet<'a> {
    pub fn new(
        catalog: &'a Catalog,
        properties: &'a BTreeMap<String, String>,
        stored: &'a Assignment,
        language: Language,
    ) -> Self {
        // NABS keeps the class of an article for good, so its own comes first.
        let class = match &stored.class {
            Some((id, _)) => catalog.classes.iter().find(|class| &class.id == id),
            None => class_property(properties).and_then(|(_, name)| catalog.named(name)),
        };
        Self {
            class,
            properties,
            stored,
            catalog,
            language,
        }
    }

    pub fn rows(&self) -> Vec<Row> {
        let own = class_property(self.properties);
        let known = own.and_then(|(_, name)| self.catalog.named(name));
        let stored = self.stored.class.is_some();
        let nabs = self.class.filter(|_| stored).map(|c| c.name.clone());
        let mut rows = vec![Row {
            name: own.map_or_else(
                || self.language.pick(CLASS[0], CLASS[1]).to_owned(),
                |(name, _)| name.to_owned(),
            ),
            standing: match (own, known, stored) {
                (None, _, false) => Standing::Empty,
                (None, _, true) => Standing::OnlyNabs,
                (Some(_), None, _) => Standing::Unfit,
                (Some(_), Some(_), false) => Standing::OnlyCad,
                (Some(_), Some(known), true) => {
                    if self.class.is_some_and(|class| class.id == known.id) {
                        Standing::Same
                    } else {
                        Standing::Differs
                    }
                }
            },
            cad: own.map(|(_, name)| name.to_owned()),
            nabs,
            hint: self
                .catalog
                .classes
                .iter()
                .map(|class| class.name.as_str())
                .collect::<Vec<_>>()
                .join(", "),
        }];
        for attribute in self.class.into_iter().flat_map(|class| &class.attributes) {
            let cad = property(self.properties, &attribute.name);
            let parsed = cad.and_then(|text| attribute.constraint.parse(text));
            let nabs = self.stored.values.get(&attribute.id);
            rows.push(Row {
                name: attribute.name.clone(),
                standing: match (cad, &parsed, nabs) {
                    (None, _, None) => Standing::Empty,
                    (None, _, Some(_)) => Standing::OnlyNabs,
                    (Some(_), None, _) => Standing::Unfit,
                    (Some(_), Some(_), None) => Standing::OnlyCad,
                    (Some(_), Some(parsed), Some(nabs)) if parsed == nabs => Standing::Same,
                    _ => Standing::Differs,
                },
                cad: cad.map(str::to_owned),
                nabs: nabs.map(|value| value.text(self.language)),
                hint: attribute.constraint.hint(self.language),
            });
        }
        rows
    }

    /// Sends what stands in the design to NABS. What the design does not
    /// have stays in NABS as it is. Gives the number of values sent.
    pub fn send(&self, nabs: &Nabs, article: &str) -> std::result::Result<usize, AttributeError> {
        let say = |de: String, en: String| {
            AttributeError::Settle(if self.language == Language::De {
                de
            } else {
                en
            })
        };
        let rows = self.rows();
        if let Some(row) = rows.iter().find(|row| row.standing == Standing::Unfit) {
            let (name, hint) = (&row.name, &row.hint);
            return Err(say(
                format!("{name} passt nicht. Erlaubt: {hint}"),
                format!("{name} does not fit. Allowed: {hint}"),
            ));
        }
        let Some(class) = self.class else {
            return Err(say(
                format!("Zuerst die Klasse eintragen: {}", rows[0].hint),
                format!("Enter the class first: {}", rows[0].hint),
            ));
        };
        if rows[0].standing == Standing::Differs {
            return Err(say(
                "NABS behält die Klasse eines Artikels. Aus NABS übernehmen.".into(),
                "NABS keeps the class of an article. Take it from NABS.".into(),
            ));
        }
        let mut next = self.stored.clone();
        // The newest class, unless it has dropped something this article still holds.
        let holds = |id: &String| class.attributes.iter().any(|a| &a.id == id);
        if next.class.is_none() || next.values.keys().all(holds) {
            next.class = Some((class.id.clone(), class.revision));
        }
        let mut sent = 0;
        for attribute in &class.attributes {
            if let Some(value) = property(self.properties, &attribute.name)
                .and_then(|text| attribute.constraint.parse(text))
                && next.values.get(&attribute.id) != Some(&value)
            {
                next.values.insert(attribute.id.clone(), value);
                sent += 1;
            }
        }
        if sent == 0 && self.stored.class.is_some() {
            return Ok(0);
        }
        let missing: Vec<&str> = class
            .attributes
            .iter()
            .filter(|a| a.required && !next.values.contains_key(&a.id))
            .map(|a| a.name.as_str())
            .collect();
        if !missing.is_empty() {
            let missing = missing.join(", ");
            return Err(say(
                format!("Noch nötig: {missing}"),
                format!("Still needed: {missing}"),
            ));
        }
        next.store(nabs, article)?;
        Ok(sent)
    }

    /// What NABS has and the design has not, or has differently, as properties for the design.
    pub fn take(&self) -> BTreeMap<String, String> {
        self.rows()
            .into_iter()
            .filter(|row| row.standing != Standing::Same)
            .filter_map(|row| Some((row.name, row.nabs?)))
            .collect()
    }
}

fn property<'a>(properties: &'a BTreeMap<String, String>, name: &str) -> Option<&'a str> {
    let value = properties.get(name)?.trim();
    (!value.is_empty()).then_some(value)
}

fn class_property(properties: &BTreeMap<String, String>) -> Option<(&'static str, &str)> {
    CLASS
        .into_iter()
        .find_map(|name| Some((name, property(properties, name)?)))
}
