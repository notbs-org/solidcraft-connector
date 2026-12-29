//! German and English, chosen once per run.
use crate::{documents::DocumentError, nabs::NabsError, solidcraft::CadError};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    De,
    #[default]
    En,
}

impl Language {
    /// From `LC_ALL`, `LC_MESSAGES` or `LANG`; English for everything but German.
    pub fn of_system() -> Self {
        let set = ["LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .find_map(|name| std::env::var(name).ok().filter(|value| !value.is_empty()));
        match set {
            Some(value) if value.starts_with("de") => Self::De,
            _ => Self::En,
        }
    }

    pub fn pick<'a>(self, de: &'a str, en: &'a str) -> &'a str {
        match self {
            Self::De => de,
            Self::En => en,
        }
    }

    /// A NABS unit as people write it.
    pub fn unit(self, code: &str) -> &str {
        match code {
            "EA" => self.pick("St.", "pcs"),
            "M" => "m",
            other => other,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::De => "de",
            Self::En => "en",
        }
    }
}

/// An error as a person reads it.
pub fn explain(error: &(dyn std::error::Error + 'static), language: Language) -> String {
    if let Some(error) = error.downcast_ref::<NabsError>() {
        error.text(language)
    } else if let Some(error) = error.downcast_ref::<CadError>() {
        error.text(language)
    } else if let Some(error) = error.downcast_ref::<DocumentError>() {
        error.text(language)
    } else {
        error.to_string()
    }
}
