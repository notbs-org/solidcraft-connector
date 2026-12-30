//! Which articles NABS already has for a part, and which ones a design should no longer take.
use crate::nabs::{Found, Nabs, NabsError, escape};
use serde::Deserialize;
use serde_json::{Value, json};

/// How many articles are offered for one part.
const OFFERED: usize = 6;

/// Why new designs should do without an article.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Leaving {
    PhaseOut,
    Obsolete,
    Blocked,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Warning {
    pub why: Leaving,
    /// What a person approved in NABS to take instead.
    pub successor: Option<Found>,
    /// There is one, but the API access may not see it.
    pub hidden: bool,
}

/// Nothing for an article that may be used.
pub fn warning(nabs: &Nabs, id: &str) -> Result<Option<Warning>, NabsError> {
    #[derive(Deserialize)]
    struct Recommendation {
        article_id: String,
        sku: String,
        name: String,
    }
    #[derive(Deserialize)]
    struct Substitutions {
        recommendation: Option<Recommendation>,
    }
    let path = format!("/v1/articles/{}", escape(id));
    let known: Value = nabs.get(&format!("{path}/management"))?;
    // Draft and active are both fine for a design.
    let Ok(why) = Leaving::deserialize(&known["lifecycle"]) else {
        return Ok(None);
    };
    let mut warning = Warning {
        why,
        successor: None,
        hidden: false,
    };
    if known["replacement_count"].as_u64().unwrap_or(0) > 0 {
        match nabs.get::<Substitutions>(&format!("{path}/substitutions")) {
            Err(NabsError::Refused { status: 403, .. }) => warning.hidden = true,
            other => {
                warning.successor = other?.recommendation.map(|r| Found {
                    id: r.article_id,
                    sku: r.sku,
                    name: r.name,
                    kind: None,
                });
            }
        }
    }
    Ok(Some(warning))
}

/// Articles in use whose name is like that of the part, the closest first.
pub fn similar(nabs: &Nabs, sku: &str, name: &str) -> Result<Vec<Found>, NabsError> {
    #[derive(Deserialize)]
    struct Page {
        items: Vec<Found>,
    }
    let mut found: Vec<Found> = Vec::new();
    for query in queries(name) {
        let page: Page = nabs.post(
            "/v1/articles:catalog",
            &json!({
                "query": query,
                "filters": { "lifecycle": ["active"] },
                // One more, as the part itself may be among them.
                "limit": OFFERED + 1,
            }),
        )?;
        for article in page.items {
            if article.sku != sku && found.iter().all(|known| known.id != article.id) {
                found.push(article);
            }
        }
        if !found.is_empty() {
            break;
        }
    }
    found.truncate(OFFERED);
    Ok(found)
}

/// The whole name, then without sizes: `Cross member 500 mm` is also asked for as `Cross member`.
fn queries(name: &str) -> Vec<String> {
    // NABS takes eight words.
    let words: Vec<&str> = name.split_whitespace().take(8).collect();
    let plain = |word: &&str| {
        word.chars().filter(|c| c.is_alphabetic()).count() > 2
            && !word.chars().any(|c| c.is_ascii_digit())
    };
    let short: Vec<&str> = words.iter().copied().filter(plain).collect();
    let mut queries: Vec<String> = [words, short]
        .iter()
        .map(|words| words.join(" ").chars().take(120).collect())
        .filter(|query: &String| !query.is_empty())
        .collect();
    queries.dedup();
    queries
}

#[cfg(test)]
mod tests {
    use super::queries;

    #[test]
    fn a_size_in_the_name_does_not_hide_other_sizes() {
        let both = ["Cross member 500 mm", "Cross member"];
        assert_eq!(queries("Cross member  500 mm"), both);
        assert_eq!(queries("Motor bracket"), ["Motor bracket"]);
        assert_eq!(queries("6202"), ["6202"]);
        assert!(queries(" ").is_empty());
    }
}
