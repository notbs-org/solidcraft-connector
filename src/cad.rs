//! What every CAD system can say about an assembly. Reading a program's data ends here and
//! everything about NABS starts here, so another CAD system only needs its own reader.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// How much of a part one piece of the assembly above it takes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Amount {
    Pieces(u64),
    /// In whole millimetres, rounded half up.
    Millimetres(u64),
    /// The CAD system could not work it out; the text says why.
    Unknown(String),
}

/// One part or assembly, as often as `amount` says in the assembly above it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Part {
    /// The part number as typed in the CAD system.
    pub number: Option<String>,
    pub name: String,
    /// What the CAD system calls it, to find it there.
    pub component: String,
    pub revision: Option<String>,
    pub drawing_number: Option<String>,
    pub material: Option<String>,
    pub finish: Option<String>,
    /// What people wrote down about the part by name, such as `Surface` = `zinc plated`.
    #[serde(default)]
    pub properties: BTreeMap<String, String>,
    /// What one piece weighs with everything inside it, or one metre of what is measured in metres.
    /// Missing when the CAD system cannot know it.
    pub mass_g: Option<f64>,
    /// Bought as it is: nothing inside it matters.
    pub bought: bool,
    pub amount: Amount,
    /// Empty for a single part and for everything bought.
    pub parts: Vec<Part>,
}

/// An assembly file as read, in the state (configuration, parameters) that was asked for.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Assembly {
    pub file: String,
    pub top: Part,
    /// What the CAD system warned about.
    pub warnings: Vec<String>,
}
