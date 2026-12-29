//! What a design means for buying: prices, suppliers, stock and delivery times as NABS has them.
//! The total is worked out by NABS; here nothing is calculated but the difference of two totals.
use crate::{
    mapping::{Need, Plan},
    nabs::{Nabs, NabsError, escape},
    sync::{Report, preview},
};
use nabs_values::{Decimal, Money};
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, btree_map::Entry};

#[derive(Clone, Debug, Serialize)]
pub struct Costs {
    /// Material for one piece; missing while a price is missing or another currency is in it.
    pub total: Option<Money>,
    /// The API access may not see purchase prices.
    pub withheld: bool,
    /// Somebody edits a draft of this structure, so NABS cannot work out the total.
    pub draft_in_work: bool,
    pub without_price: Vec<String>,
    pub without_supplier: Vec<String>,
    pub lines: Vec<Line>,
    /// The company runs no warehouse, or the API access may not see it.
    pub stock_unknown: bool,
    /// The longest delivery time in days among everything that is not in stock.
    pub longest_delivery_days: Option<u64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Line {
    #[serde(flatten)]
    pub need: Need,
    /// NABS does not know the article yet.
    pub new: bool,
    /// Such as `0.18 EUR / 1 EA`.
    pub price: Option<String>,
    pub supplier: Option<String>,
    pub delivery_days: Option<u64>,
    pub stock: Option<Stock>,
    /// Less in stock, and not reserved, than one piece takes.
    pub short: bool,
}

/// All warehouses together.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Stock {
    pub available: Decimal,
    pub reserved: Decimal,
    pub on_order: Decimal,
    /// The earliest day a purchase order still brings some.
    pub expected: Option<String>,
}

pub fn costs(nabs: &Nabs, plan: &Plan) -> Result<Costs, NabsError> {
    let report = preview(nabs, plan)?;
    let mut suppliers = BTreeMap::new();
    let mut stock_unknown = false;
    let lines = plan
        .needs()
        .into_iter()
        .map(|need| line(nabs, need, &mut suppliers, &mut stock_unknown))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(sum_up(&report, lines, stock_unknown))
}

fn sum_up(report: &Report, lines: Vec<Line>, stock_unknown: bool) -> Costs {
    let owned = |skus: Vec<&str>| skus.into_iter().map(str::to_owned).collect();
    Costs {
        total: report.cost().cloned(),
        withheld: report
            .plausibility
            .as_ref()
            .is_some_and(|p| p.costs_withheld),
        draft_in_work: report.conflicted(),
        without_price: owned(report.found("no_price")),
        without_supplier: owned(report.found("no_supplier")),
        longest_delivery_days: lines
            .iter()
            .filter(|line| line.short)
            .filter_map(|line| line.delivery_days)
            .max(),
        stock_unknown,
        lines,
    }
}

fn line(
    nabs: &Nabs,
    need: Need,
    suppliers: &mut BTreeMap<String, Option<String>>,
    stock_unknown: &mut bool,
) -> Result<Line, NabsError> {
    let article = nabs.article(&need.sku)?;
    let commercial = article
        .as_ref()
        .and_then(|article| article.commercial.clone())
        .unwrap_or(Value::Null);
    let price = &commercial["purchase_price"];
    let preferred = &commercial["preferred_supplier"];
    let supplier = match preferred["partner_id"].as_str() {
        None => None,
        Some(id) => match suppliers.entry(id.to_owned()) {
            Entry::Occupied(known) => known.get().clone(),
            Entry::Vacant(open) => {
                let partner: Option<Value> = nabs.find(&format!("/v1/partners/{}", escape(id)))?;
                let name = partner.and_then(|partner| partner["name"].as_str().map(str::to_owned));
                open.insert(name).clone()
            }
        },
    };
    let stock = if article.is_none() || *stock_unknown {
        None
    } else {
        match stock(nabs, &need.sku) {
            Err(NabsError::Refused {
                status: 403 | 502..=504,
                ..
            }) => {
                *stock_unknown = true;
                None
            }
            other => other?,
        }
    };
    let available = stock
        .as_ref()
        .map_or(Decimal::ZERO, |stock| stock.available);
    Ok(Line {
        new: article.is_none(),
        price: price["amount"].as_str().map(|amount| {
            let field = |value: &Value| value.as_str().unwrap_or_default().to_owned();
            format!(
                "{} {} / {} {}",
                with_cents(amount),
                field(&price["currency"]),
                field(&price["per"]["value"]),
                field(&price["per"]["unit"])
            )
        }),
        supplier,
        delivery_days: preferred["lead_time_days"].as_u64(),
        short: !*stock_unknown && available < need.quantity,
        stock,
        need,
    })
}

/// `23.4` reads better as `23.40`; more decimals stay.
fn with_cents(amount: &str) -> String {
    match amount.split_once('.') {
        None => format!("{amount}.00"),
        Some((_, cents)) if cents.len() == 1 => format!("{amount}0"),
        Some(_) => amount.to_owned(),
    }
}

/// Nothing when the article has never been in stock, ordered or reserved.
fn stock(nabs: &Nabs, sku: &str) -> Result<Option<Stock>, NabsError> {
    let path = format!("/v1/inventory/article-stock?sku={}", escape(sku));
    let Some(answer) = nabs.find::<Value>(&path)? else {
        return Ok(None);
    };
    let mut stock = Stock {
        available: Decimal::ZERO,
        reserved: Decimal::ZERO,
        on_order: Decimal::ZERO,
        expected: None,
    };
    for warehouse in answer["warehouses"].as_array().into_iter().flatten() {
        for (sum, key) in [
            (&mut stock.available, "available"),
            (&mut stock.reserved, "reserved"),
            (&mut stock.on_order, "on_order"),
        ] {
            *sum = quantity(&warehouse[key])
                .and_then(|value| sum.checked_add(&value).ok())
                .ok_or_else(|| NabsError::Answer(format!("{sku}: {key}")))?;
        }
        let dates = warehouse["purchase_orders"]
            .as_array()
            .into_iter()
            .flatten();
        let first = dates
            .filter_map(|order| order["expected_date"].as_str())
            .min();
        if let Some(date) = first
            && stock.expected.as_deref().is_none_or(|known| date < known)
        {
            stock.expected = Some(date.to_owned());
        }
    }
    Ok(Some(stock))
}

/// A decimal text, a whole number, or `{ value, unit }`.
fn quantity(value: &Value) -> Option<Decimal> {
    match value {
        Value::Object(fields) => quantity(fields.get("value")?),
        Value::Number(number) => Decimal::new(number.as_i64()?.into(), 0).ok(),
        other => serde_json::from_value(other.clone()).ok(),
    }
}

/// A part a design change needs more or less of.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Shift {
    pub sku: String,
    pub name: String,
    pub unit: &'static str,
    pub before: Decimal,
    pub after: Decimal,
}

#[derive(Clone, Debug, Serialize)]
pub struct Impact {
    pub shifts: Vec<Shift>,
    pub before: Costs,
    pub after: Costs,
    /// Only when both totals are complete and in one currency.
    pub difference: Option<Money>,
}

/// What changes for buying when the design changes from one state to another. Stores nothing.
pub fn impact(nabs: &Nabs, before: &Plan, after: &Plan) -> Result<Impact, NabsError> {
    let shifts = shifts(&before.needs(), &after.needs());
    let (before, after) = (costs(nabs, before)?, costs(nabs, after)?);
    let difference = match (&before.total, &after.total) {
        (Some(a), Some(b)) if a.currency() == b.currency() => {
            Money::from_minor(b.minor_units() - a.minor_units(), b.currency()).ok()
        }
        _ => None,
    };
    Ok(Impact {
        shifts,
        before,
        after,
        difference,
    })
}

pub fn shifts(before: &[Need], after: &[Need]) -> Vec<Shift> {
    let mut found: BTreeMap<&str, Shift> = BTreeMap::new();
    for need in before {
        found.insert(
            &need.sku,
            Shift {
                sku: need.sku.clone(),
                name: need.name.clone(),
                unit: need.unit,
                before: need.quantity,
                after: Decimal::ZERO,
            },
        );
    }
    for need in after {
        found
            .entry(&need.sku)
            .or_insert_with(|| Shift {
                sku: need.sku.clone(),
                name: need.name.clone(),
                unit: need.unit,
                before: Decimal::ZERO,
                after: Decimal::ZERO,
            })
            .after = need.quantity;
    }
    found
        .into_values()
        .filter(|shift| shift.before != shift.after)
        .collect()
}
