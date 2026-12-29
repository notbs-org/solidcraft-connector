//! Preview, import and comparison. The connector keeps no state of its own: what is new and what
//! has changed is always asked from NABS.
use crate::{
    mapping::{Item, Plan, article_number, contents},
    nabs::{Article, Body, Nabs, NabsError, escape},
    text::Language,
};
use nabs_values::{Decimal, Money};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use ureq::http::Method;

/// What an import did or, as a preview, would do.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Report {
    #[serde(default)]
    pub import_id: Option<String>,
    pub dry_run: bool,
    pub articles: Articles,
    /// Subassemblies first, the whole assembly last.
    pub revisions: Vec<Revision>,
    pub conflicts: Vec<Conflict>,
    /// Articles nobody has given a kind yet. NABS takes their weight once they have one.
    #[serde(default)]
    pub without_kind: Vec<String>,
    #[serde(default)]
    pub plausibility: Option<Plausibility>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Articles {
    pub created: Vec<Named>,
    pub updated: Vec<Named>,
    pub unchanged: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Named {
    pub sku: String,
    pub name: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Revision {
    pub sku: String,
    pub revision: String,
    pub identifier: String,
    pub outcome: Outcome,
    pub status: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Created,
    Unchanged,
    /// People work on a draft; an import would be refused.
    Conflict,
}

/// Something NABS holds differently and keeps.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Conflict {
    pub sku: String,
    pub field: String,
    #[serde(default)]
    pub stored: Option<String>,
    #[serde(default)]
    pub imported: Option<String>,
    pub detail: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Plausibility {
    #[serde(default)]
    pub cost: Option<Money>,
    #[serde(default)]
    pub costs_withheld: bool,
    #[serde(default)]
    pub findings: Vec<Finding>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Finding {
    pub code: String,
    #[serde(default)]
    pub sku: Option<String>,
}

impl Report {
    /// The material cost NABS worked out for exactly this structure. A part a person is working
    /// on would be counted as it stands there, so then there is none.
    pub fn cost(&self) -> Option<&Money> {
        if self
            .revisions
            .iter()
            .any(|r| r.outcome == Outcome::Conflict)
        {
            return None;
        }
        self.plausibility.as_ref()?.cost.as_ref()
    }

    pub fn found(&self, code: &str) -> Vec<&str> {
        let findings = self.plausibility.iter().flat_map(|p| &p.findings);
        findings
            .filter(|finding| finding.code == code)
            .filter_map(|finding| finding.sku.as_deref())
            .collect()
    }

    pub fn conflicted(&self) -> bool {
        self.revisions
            .iter()
            .any(|r| r.outcome == Outcome::Conflict)
    }

    /// Nothing would change: every article and every revision is there already.
    pub fn nothing_new(&self) -> bool {
        self.articles.created.is_empty()
            && self.articles.updated.is_empty()
            && self
                .revisions
                .iter()
                .all(|r| r.outcome == Outcome::Unchanged)
    }
}

const IMPORT: &str = "/v1/manufacturing/boms:import";

fn body(plan: &Plan) -> Result<Value, NabsError> {
    plan.import().ok_or_else(|| {
        let first = plan.issues.iter().find(|issue| issue.blocks());
        NabsError::Setup(first.map_or_else(String::new, |issue| issue.text(Language::En)))
    })
}

/// Asks NABS what an import would do. Writes nothing.
pub fn preview(nabs: &Nabs, plan: &Plan) -> Result<Report, NabsError> {
    let report = nabs.post(&format!("{IMPORT}?dry_run=true"), &body(plan)?)?;
    Ok(tidy(report))
}

/// Leaves out what is no conflict or said already: bought parts often have nothing but their number
/// for a name, a draft in work shows as the outcome of its revision, and a weight that waits for
/// the kind of an article is one list instead of a line each.
fn tidy(mut report: Report) -> Report {
    let in_work: BTreeSet<String> = report
        .revisions
        .iter()
        .filter(|r| r.outcome == Outcome::Conflict)
        .map(|r| r.sku.clone())
        .collect();
    let waits =
        |conflict: &Conflict| conflict.field == "net_weight_kg" && conflict.stored.is_none();
    let waiting = report.conflicts.iter().filter(|conflict| waits(conflict));
    report.without_kind = waiting.map(|conflict| conflict.sku.clone()).collect();
    report.conflicts.retain(|conflict| {
        if waits(conflict) {
            return false;
        }
        if conflict.field == "structure" {
            return !in_work.contains(&conflict.sku);
        }
        conflict.field != "name"
            || conflict.imported.as_deref().map(article_number).as_deref()
                != Some(conflict.sku.as_str())
    });
    report
}

/// Creates missing articles and draft revisions, all or nothing. `key` stands for one decision of
/// a person: repeating it after a lost answer returns the same report.
pub fn import(nabs: &Nabs, plan: &Plan, key: &str) -> Result<Report, NabsError> {
    nabs.call(&Method::POST, IMPORT, &Body::Json(&body(plan)?), Some(key))
        .map(tidy)
}

/// One assembly beside what NABS holds for it.
#[derive(Clone, Debug, Serialize)]
pub struct Comparison {
    pub sku: String,
    pub name: String,
    /// The draft, or the newest released revision; missing when NABS has none.
    pub against: Option<Against>,
    pub cad_revision: Option<String>,
    pub changes: Vec<Change>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Against {
    pub revision: String,
    pub status: String,
    /// The CAD revision it was imported from.
    pub cad_revision: Option<String>,
}

/// A line that is not the same on both sides.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Change {
    pub sku: String,
    pub name: String,
    pub cad: Option<Decimal>,
    pub nabs: Option<Decimal>,
}

impl Comparison {
    pub fn same(&self) -> bool {
        self.against.is_some() && self.changes.is_empty()
    }

    /// Another CAD revision with the same parts, or the same one with others: worth a look.
    pub fn revision_differs(&self) -> bool {
        self.against
            .as_ref()
            .and_then(|against| against.cad_revision.as_ref())
            .is_some_and(|stored| Some(stored) != self.cad_revision.as_ref())
    }
}

#[derive(Deserialize)]
struct Bom {
    revision: String,
    status: String,
    lines: Vec<Line>,
    #[serde(default)]
    origin: Option<Origin>,
}

#[derive(Deserialize)]
struct Line {
    sku: String,
    name: String,
    quantity: Quantity,
}

#[derive(Deserialize)]
struct Quantity {
    value: Decimal,
}

#[derive(Deserialize)]
struct Origin {
    #[serde(default)]
    cad_revision: Option<String>,
}

/// Compares every assembly of the design with NABS.
pub fn compare(nabs: &Nabs, plan: &Plan) -> Result<Vec<Comparison>, NabsError> {
    plan.assemblies()
        .into_iter()
        .map(|(sku, item)| {
            let stored = newest(nabs, sku)?;
            Ok(Comparison {
                sku: sku.to_owned(),
                name: item.name.clone(),
                cad_revision: item.revision.clone(),
                changes: stored
                    .as_ref()
                    .map(|bom| changes(item, &bom.lines))
                    .unwrap_or_default(),
                against: stored.map(|bom| Against {
                    revision: bom.revision,
                    status: bom.status,
                    cad_revision: bom.origin.and_then(|origin| origin.cad_revision),
                }),
            })
        })
        .collect()
}

fn newest(nabs: &Nabs, sku: &str) -> Result<Option<Bom>, NabsError> {
    #[derive(Deserialize)]
    struct Listing {
        items: Vec<Entry>,
    }
    #[derive(Deserialize)]
    struct Entry {
        revision: String,
        #[serde(default)]
        released_at: Option<String>,
    }
    let path = format!("/v1/manufacturing/boms/{}", escape(sku));
    if let Some(draft) = nabs.find(&format!("{path}/draft"))? {
        return Ok(Some(draft));
    }
    let listing: Listing = nabs.get(&format!(
        "/v1/manufacturing/boms?sku={}&status=released&limit=100",
        escape(sku)
    ))?;
    let newest = listing
        .items
        .into_iter()
        // Revisions from before releases had a time count as older.
        .max_by(|a, b| a.released_at.cmp(&b.released_at));
    match newest {
        Some(entry) => nabs.find(&format!("{path}/{}", escape(&entry.revision))),
        None => Ok(None),
    }
}

fn changes(item: &Item, lines: &[Line]) -> Vec<Change> {
    let mut found: BTreeMap<String, Change> = BTreeMap::new();
    for (sku, quantity) in contents(item) {
        let name = item
            .items
            .iter()
            .find(|inner| inner.sku.as_deref() == Some(&sku))
            .map(|inner| inner.name.clone())
            .unwrap_or_default();
        found.insert(
            sku.clone(),
            Change {
                sku,
                name,
                cad: Some(quantity),
                nabs: None,
            },
        );
    }
    for line in lines {
        let change = found.entry(line.sku.clone()).or_insert_with(|| Change {
            sku: line.sku.clone(),
            name: line.name.clone(),
            cad: None,
            nabs: None,
        });
        change.nabs = Some(match change.nabs {
            Some(sum) => sum.checked_add(&line.quantity.value).unwrap_or(sum),
            None => line.quantity.value,
        });
    }
    found.into_values().filter(|c| c.cad != c.nabs).collect()
}

/// The next free number of a series: `CV-MB-` and `CV-MB-010` both ask for the one after the highest
/// `CV-MB-…`. A proposal, nothing is reserved.
pub fn next_number(nabs: &Nabs, like: &str) -> Result<String, NabsError> {
    #[derive(Deserialize)]
    struct Next {
        sku: String,
    }
    let like = like.trim().to_uppercase();
    let prefix = like.trim_end_matches(|letter: char| letter.is_ascii_digit());
    let next: Next = nabs.get(&format!("/v1/articles:next-sku?prefix={}", escape(prefix)))?;
    Ok(next.sku)
}

/// Registers one article a person decided on. An existing article number is refused by NABS.
pub fn create_article(nabs: &Nabs, sku: &str, name: &str) -> Result<Article, NabsError> {
    let _: Value = nabs.post(
        "/v1/articles:register",
        &json!({ "sku": sku, "name": name }),
    )?;
    nabs.article(sku)?
        .ok_or_else(|| NabsError::Answer("the new article cannot be read".into()))
}

/// Where an article is used, nearest assembly first.
#[derive(Clone, Debug, Serialize)]
pub struct Usage {
    pub sku: String,
    pub name: String,
    pub revision: String,
    /// With its unit, for one piece of the assembly.
    pub quantity: String,
}

pub fn where_used(nabs: &Nabs, sku: &str) -> Result<Vec<Usage>, NabsError> {
    let path = format!(
        "/v1/manufacturing/where-used/{}?mode=direct&include=drafts",
        escape(sku)
    );
    let answer: Value = nabs.find(&path)?.unwrap_or(Value::Null);
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let items = answer["items"].as_array().into_iter().flatten();
    Ok(items
        .map(|item| Usage {
            sku: text(&item["parent"]["sku"]),
            name: text(&item["parent"]["name"]),
            revision: text(&item["parent"]["revision"]),
            quantity: format!(
                "{} {}",
                text(&item["quantity"]["value"]),
                text(&item["quantity"]["unit"])
            ),
        })
        .collect())
}
