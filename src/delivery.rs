//! When everything a design takes could be there if it were ordered today. NABS works out the days
//! from stock, open purchase orders and lead times; here only the last one is picked.
use crate::{
    mapping::Need,
    nabs::{Nabs, NabsError},
};
use serde::Deserialize;
use serde_json::json;

/// As many lines as NABS takes in one question.
const LINES: usize = 50;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Delivery {
    /// The day the last part with a known day is there, such as `2027-01-20`.
    pub day: Option<String>,
    /// What comes on that day, when it is later than today.
    pub last: Vec<String>,
    /// Articles without a day: new to NABS, or without a lead time.
    pub undated: Vec<String>,
}

#[derive(Deserialize)]
struct Proposal {
    today: String,
    lines: Vec<Line>,
}

#[derive(Deserialize)]
struct Line {
    sku: String,
    delivery_date: Option<String>,
}

/// Nothing when the API access may not ask, or purchasing does not answer.
pub fn delivery(nabs: &Nabs, needs: &[Need]) -> Result<Option<Delivery>, NabsError> {
    let mut found = Delivery::default();
    for some in needs.chunks(LINES) {
        let line = |need: &Need| {
            let quantity = json!({ "value": need.quantity.to_string(), "unit": need.unit });
            json!({ "sku": need.sku, "quantity": quantity })
        };
        let lines: Vec<_> = some.iter().map(line).collect();
        let path = "/v1/procurement/delivery-date-proposal";
        let answer: Proposal = match nabs.post(path, &json!({ "lines": lines })) {
            Err(NabsError::Refused {
                status: 403 | 404 | 502..=504,
                ..
            }) => return Ok(None),
            other => other?,
        };
        for line in answer.lines {
            let Some(day) = line.delivery_date else {
                found.undated.push(line.sku);
                continue;
            };
            // Days are written so that the later one is the greater text.
            if found.day.as_ref().is_none_or(|known| day > *known) {
                found.last.clear();
                found.day = Some(day.clone());
            }
            if found.day.as_ref() == Some(&day) && day > answer.today {
                found.last.push(line.sku);
            }
        }
    }
    Ok(Some(found))
}
