//! SolidCraft through `solidcraft-cli`, the interface it supports for other programs. A design
//! file is read as it was last saved; nothing here needs the desktop app to run.
use crate::{
    cad::{Amount, Assembly, Part},
    text::Language,
};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// Where a component keeps the NABS article it stands for.
pub const ARTICLE_KEY: &str = "org.notbs.article";

/// Names of the free property that holds a drawing number.
const DRAWING_NUMBER: [&str; 4] = [
    "drawingnumber",
    "drawingno",
    "zeichnungsnummer",
    "zeichnungsnr",
];

#[derive(Debug, thiserror::Error)]
pub enum CadError {
    #[error(
        "solidcraft-cli was not found at {0}; install SolidCraft or name the program in the settings"
    )]
    NoProgram(PathBuf),
    #[error("{path}: {source}")]
    File { path: PathBuf, source: io::Error },
    #[error("SolidCraft: {0}")]
    Refused(String),
    #[error("SolidCraft answered in a form this version does not understand: {0}")]
    Answer(String),
    /// The connection to the open window.
    #[error("the connection to SolidCraft broke: {0}")]
    Lost(String),
    #[error("{0} was saved by somebody else in the meantime; nothing was changed")]
    Changed(PathBuf),
}

impl CadError {
    pub fn text(&self, language: Language) -> String {
        match self {
            Self::NoProgram(path) if language == Language::De => format!(
                "solidcraft-cli wurde unter {} nicht gefunden. SolidCraft installieren oder das Programm mit --solidcraft angeben.",
                path.display()
            ),
            Self::Answer(detail) if language == Language::De => {
                format!("Diese Version versteht die Antwort von SolidCraft nicht: {detail}")
            }
            Self::Lost(detail) if language == Language::De => {
                format!("Die Verbindung zu SolidCraft ist abgebrochen: {detail}")
            }
            Self::Changed(path) if language == Language::De => format!(
                "{} wurde inzwischen anderswo gespeichert. Nichts wurde geändert.",
                path.display()
            ),
            other => other.to_string(),
        }
    }
}

type Result<T> = std::result::Result<T, CadError>;

/// Which state of the design to read; the saved one without any changes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct State {
    /// A row of the configuration table.
    #[serde(default)]
    pub configuration: Option<String>,
    /// Parameters with other expressions, such as `length` = `3000 mm`.
    #[serde(default)]
    pub parameters: Vec<(String, String)>,
}

impl State {
    pub(crate) fn commands(&self) -> Vec<Value> {
        let row = self.configuration.iter().map(|row| {
            command(
                "config.activate",
                json!({ "row": row, "refuse_failures": true }),
            )
        });
        let parameters = self.parameters.iter().map(|(name, value)| {
            command(
                "parameters.change",
                json!({ "name": name, "expression": value }),
            )
        });
        row.chain(parameters).collect()
    }
}

/// What a person can choose from before reading a design.
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct Choices {
    pub configurations: Vec<String>,
    pub parameters: Vec<(String, String)>,
    pub drawings: Vec<Drawing>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Drawing {
    pub id: Value,
    pub name: String,
}

pub struct SolidCraft {
    program: PathBuf,
}

pub(crate) fn command(name: &str, params: Value) -> Value {
    json!({ "command": name, "params": params })
}

impl SolidCraft {
    pub fn new(program: Option<&Path>) -> Self {
        Self {
            program: program.map_or_else(|| "solidcraft-cli".into(), Path::to_owned),
        }
    }

    pub fn version(&self) -> Result<String> {
        let output = Command::new(&self.program)
            .arg("--version")
            .output()
            .map_err(|error| self.not_started(error))?;
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    }

    fn not_started(&self, source: io::Error) -> CadError {
        if source.kind() == io::ErrorKind::NotFound {
            CadError::NoProgram(self.program.clone())
        } else {
            CadError::File {
                path: self.program.clone(),
                source,
            }
        }
    }

    /// Runs commands on a design and gives the result of each. The file stays as it is unless
    /// `save` names one to write.
    pub(crate) fn run(
        &self,
        design: &Path,
        commands: &[Value],
        save: Option<&Path>,
    ) -> Result<Vec<Value>> {
        let failed = |path: &Path| {
            let path = path.to_owned();
            move |source| CadError::File { path, source }
        };
        // A clear message for a wrong path, rather than the program's own.
        fs::File::open(design).map_err(failed(design))?;
        let folder = tempfile::tempdir().map_err(failed(&std::env::temp_dir()))?;
        let script = folder.path().join("script.json");
        let results = folder.path().join("results.json");
        fs::write(&script, json!({ "commands": commands }).to_string()).map_err(failed(&script))?;
        let mut call = Command::new(&self.program);
        call.arg("run").arg(&script).arg("--in").arg(design);
        call.arg("--results").arg("--json-out").arg(&results);
        if let Some(save) = save {
            call.arg("--save").arg(save);
        }
        let output = call
            .stdin(Stdio::null())
            .output()
            .map_err(|error| self.not_started(error))?;
        let message = || refused(&output.stderr);
        let text = fs::read_to_string(&results).map_err(|_| message())?;
        let answer: Value =
            serde_json::from_str(&text).map_err(|error| CadError::Answer(error.to_string()))?;
        if let Some(error) = answer["error"]["error"].as_str() {
            return Err(CadError::Refused(error.to_owned()));
        }
        if !output.status.success() {
            return Err(message());
        }
        let list = answer
            .as_array()
            .or_else(|| answer["results"].as_array())
            .ok_or_else(|| CadError::Answer("no results".into()))?;
        if list.len() != commands.len() {
            return Err(CadError::Answer(format!(
                "{} results for {} commands",
                list.len(),
                commands.len()
            )));
        }
        Ok(list.clone())
    }

    /// A picture of the design as PNG.
    pub(crate) fn picture(&self, design: &Path, png: &Path) -> Result<()> {
        let output = Command::new(&self.program)
            .arg("snapshot")
            .arg(design)
            .arg("--out")
            .arg(png)
            .args(["--no-grid", "--no-axes"])
            .stdin(Stdio::null())
            .output()
            .map_err(|error| self.not_started(error))?;
        if output.status.success() && png.is_file() {
            return Ok(());
        }
        Err(refused(&output.stderr))
    }

    pub fn choices(&self, design: &Path) -> Result<Choices> {
        let results = self.run(
            design,
            &[
                command("config.table", json!({ "reply": "short" })),
                command("parameters.list", json!({ "filter": "user" })),
                command("drawing.list", json!({})),
            ],
            None,
        )?;
        let texts = |list: &Value, key: &str| -> Vec<String> {
            list.as_array()
                .into_iter()
                .flatten()
                .filter_map(|entry| text(&entry[key]))
                .collect()
        };
        Ok(Choices {
            configurations: texts(&results[0]["rows"], "name"),
            parameters: results[1]["parameters"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|entry| Some((text(&entry["name"])?, text(&entry["expression"])?)))
                .collect(),
            drawings: results[2]["drawings"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|entry| {
                    Some(Drawing {
                        id: entry["id"].clone(),
                        name: text(&entry["name"])?,
                    })
                })
                .collect(),
        })
    }
}

fn refused(stderr: &[u8]) -> CadError {
    let text = String::from_utf8_lossy(stderr);
    let text = text.trim();
    // The end of a long message says what went wrong.
    let start = text.char_indices().rev().nth(600).map_or(0, |(at, _)| at);
    CadError::Refused(text[start..].to_owned())
}

/// Reading an assembly.
impl SolidCraft {
    pub fn read(&self, design: &Path, state: &State) -> Result<Assembly> {
        let name = |part: Option<&std::ffi::OsStr>| {
            part.unwrap_or_default().to_string_lossy().into_owned()
        };
        read(
            |commands| self.run(design, commands, None),
            state,
            &name(design.file_name()),
            &name(design.file_stem()),
        )
    }

    /// Writes an article's number into a component (`root` is the design itself), with a stable
    /// reference beside it. Nothing else about the component changes.
    pub fn assign(&self, design: &Path, component: &str, sku: &str, id: &str) -> Result<()> {
        let before = modified(design)?;
        let root = component == "root";
        let known = self.run(
            design,
            &[if root {
                command("document.metadata", json!({}))
            } else {
                command("component.metadata", json!({ "component": component }))
            }],
            None,
        )?;
        // Keeps what stands beside the reference, such as the drawing number of a design.
        let mut reference = known[0]["metadata"][ARTICLE_KEY]
            .as_object()
            .cloned()
            .unwrap_or_default();
        reference.insert("sku".into(), json!(sku));
        reference.insert("id".into(), json!(id));
        let set = if root {
            json!({ "values": { "part_number": sku, ARTICLE_KEY: reference } })
        } else {
            json!({ "component": component, "part_number": sku, "values": { ARTICLE_KEY: reference } })
        };
        let name = if root {
            "document.metadata.set"
        } else {
            "component.metadata.set"
        };
        let failed = |source| CadError::File {
            path: design.to_owned(),
            source,
        };
        let folder = design
            .parent()
            .filter(|folder| !folder.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        // Written beside the design and put in its place whole, so a failure leaves the old one.
        let new = tempfile::Builder::new()
            .prefix(".assign-")
            .suffix(".sc")
            .tempdir_in(folder)
            .map_err(failed)?;
        let saved = new.path().join("design.sc");
        self.run(design, &[command(name, set)], Some(&saved))?;
        if modified(design)? != before {
            return Err(CadError::Changed(design.to_owned()));
        }
        let permissions = fs::metadata(design).map_err(failed)?.permissions();
        fs::set_permissions(&saved, permissions).map_err(failed)?;
        fs::rename(&saved, design).map_err(failed)
    }
}

/// `ask` runs commands on the design and gives a result for each.
pub(crate) fn read(
    ask: impl Fn(&[Value]) -> Result<Vec<Value>>,
    state: &State,
    file: &str,
    stem: &str,
) -> Result<Assembly> {
    let bom = |component: Option<&Value>| {
        let mut params = json!({ "levels": "all", "group_by": ["definition"], "mass": true });
        if let Some(component) = component {
            params["component"] = component.clone();
        }
        command("assembly.bom", params)
    };
    let mut commands = state.commands();
    let first = commands.len();
    commands.extend([
        command("document.metadata", json!({})),
        command("component.list", json!({ "compact": true })),
        bom(None),
    ]);
    let results = ask(&commands)?;
    let (document, list, rows) = (&results[first], &results[first + 1], &results[first + 2]);
    let mut reader = Reader {
        names: BTreeMap::new(),
        details: BTreeMap::new(),
        contents: BTreeMap::new(),
        warnings: warnings(rows),
    };
    for component in list["components"].as_array().into_iter().flatten() {
        if let Some(name) = text(&component["name"]) {
            let ids = reader.names.entry(name).or_default();
            ids.push(component["id"].clone());
        }
    }
    let mut rows = parse_rows(rows)?;

    // Rows under another one say neither what they hold as free properties nor, for a welded
    // assembly, what is inside. Both are asked for in a second pass, until nothing is open.
    loop {
        let mut asked = Vec::new();
        let mut commands = state.commands();
        for row in &rows {
            let Some(id) = reader.id(&row.definition) else {
                continue;
            };
            if !reader.details.contains_key(&row.definition) {
                reader.details.insert(row.definition.clone(), Value::Null);
                asked.push((row.definition.clone(), false));
                commands.push(command("component.metadata", json!({ "component": id })));
            }
            if row.bom_type == "inseparable" && !reader.contents.contains_key(&row.definition) {
                reader.contents.insert(row.definition.clone(), Vec::new());
                asked.push((row.definition.clone(), true));
                commands.push(bom(Some(&id)));
            }
        }
        if asked.is_empty() {
            break;
        }
        let results = ask(&commands)?;
        for ((definition, contents), result) in asked.into_iter().zip(&results[first..]) {
            if contents {
                let inner = parse_rows(result)?;
                rows.extend(inner.iter().cloned());
                reader.warnings.extend(warnings(result));
                reader.contents.insert(definition, inner);
            } else {
                reader.details.insert(definition, result.clone());
            }
        }
    }

    let top_rows = parse_rows(&results[first + 2])?;
    let parts = reader.parts(&top_rows, 0);
    for (name, ids) in &reader.names {
        if ids.len() > 1 && rows.iter().any(|row| &row.definition == name) {
            reader.warnings.push(format!(
                "{} components are called \"{name}\"; their drawing numbers are not read",
                ids.len()
            ));
        }
    }
    reader.warnings.sort();
    reader.warnings.dedup();
    let properties = &document["properties"];
    Ok(Assembly {
        top: Part {
            number: text(&properties["part_number"]),
            name: text(&properties["description"])
                .or_else(|| text(&properties["title"]))
                .unwrap_or_else(|| stem.to_owned()),
            component: "root".into(),
            revision: text(&properties["revision"]),
            drawing_number: text(&document["metadata"][ARTICLE_KEY]["drawing_number"]),
            material: text(&properties["material"]),
            finish: text(&properties["finish"]),
            properties: texts(&document["metadata"][ARTICLE_KEY]["properties"]),
            mass_g: results[first + 2]["total_mass_g"].as_f64(),
            bought: false,
            amount: Amount::Pieces(1),
            parts,
        },
        file: file.to_owned(),
        warnings: reader.warnings,
    })
}

fn modified(path: &Path) -> Result<(u64, std::time::SystemTime)> {
    fs::metadata(path)
        .and_then(|data| Ok((data.len(), data.modified()?)))
        .map_err(|source| CadError::File {
            path: path.to_owned(),
            source,
        })
}

/// Text that says something.
fn text(value: &Value) -> Option<String> {
    let text = value.as_str()?.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// The entries of an object that say something.
fn texts(value: &Value) -> BTreeMap<String, String> {
    value
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(name, value)| Some((name.clone(), text(value)?)))
        .collect()
}

fn warnings(bom: &Value) -> Vec<String> {
    bom["warnings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(text)
        .collect()
}

/// One row of `assembly.bom` with `levels: all`.
#[derive(Clone, Debug, Deserialize)]
struct Row {
    /// `1` at the top, `1.1` below it.
    #[serde(deserialize_with = "item_number")]
    item: String,
    part_number: Option<String>,
    description: Option<String>,
    revision: Option<String>,
    bom_type: String,
    /// In the whole list.
    count: u64,
    /// In one piece of the row above; only given for rows under another.
    each: Option<u64>,
    definition: String,
    #[serde(default)]
    material: String,
    #[serde(default)]
    finish: String,
    mass_g: Option<f64>,
    quantity: Option<f64>,
    quantity_unit: Option<String>,
    quantity_unknown: Option<String>,
}

fn item_number<'de, D: serde::Deserializer<'de>>(from: D) -> std::result::Result<String, D::Error> {
    Ok(match Value::deserialize(from)? {
        Value::String(text) => text,
        other => other.to_string(),
    })
}

impl Row {
    fn depth(&self) -> usize {
        self.item.matches('.').count()
    }

    /// SolidCraft weighs one placement. A guess it makes for want of a material is none.
    fn mass(&self) -> Option<f64> {
        let mass = self.mass_g?;
        if self
            .material
            .split(';')
            .any(|name| name.trim() == NO_MATERIAL)
        {
            return None;
        }
        match (self.quantity, self.quantity_unit.as_deref()) {
            #[allow(clippy::cast_precision_loss)]
            (Some(all), Some("mm")) if all > 0.0 => Some(mass * self.count as f64 * 1000.0 / all),
            _ => Some(mass),
        }
    }

    /// For one piece of the row above. SolidCraft gives `quantity` for all placements together.
    fn amount(&self) -> Amount {
        let each = self.each.unwrap_or(self.count);
        if let Some(why) = &self.quantity_unknown {
            return Amount::Unknown(why.clone());
        }
        let Some(all) = self.quantity else {
            return Amount::Pieces(each);
        };
        if self.count == 0 {
            return Amount::Unknown("no placement".into());
        }
        #[allow(clippy::cast_precision_loss)]
        let amount = all * each as f64 / self.count as f64;
        let rounded = amount.round();
        if !(0.0..1e12).contains(&rounded) {
            return Amount::Unknown("out of range".into());
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let whole = rounded as u64;
        match self.quantity_unit.as_deref() {
            Some("mm") if whole > 0 => Amount::Millimetres(whole),
            Some("pieces") if whole > 0 && (amount - rounded).abs() < 1e-6 => Amount::Pieces(whole),
            _ => Amount::Unknown(format!("{all}")),
        }
    }
}

fn parse_rows(bom: &Value) -> Result<Vec<Row>> {
    Vec::<Row>::deserialize(&bom["rows"]).map_err(|error| CadError::Answer(error.to_string()))
}

/// The material of a body before somebody chooses one.
const NO_MATERIAL: &str = "Default";

struct Reader {
    /// Component ids by name; a name can stand for several.
    names: BTreeMap<String, Vec<Value>>,
    /// `component.metadata` by component name.
    details: BTreeMap<String, Value>,
    /// The own list of assemblies SolidCraft shows as one row.
    contents: BTreeMap<String, Vec<Row>>,
    warnings: Vec<String>,
}

impl Reader {
    /// The one component of that name.
    fn id(&self, name: &str) -> Option<Value> {
        match self.names.get(name).map(Vec::as_slice) {
            Some([id]) => Some(id.clone()),
            _ => None,
        }
    }

    /// The rows at `depth`, each with the deeper ones that follow it.
    fn parts(&self, rows: &[Row], depth: usize) -> Vec<Part> {
        let mut parts = Vec::new();
        let mut rest = rows;
        while let Some((row, after)) = rest.split_first() {
            let inside = after.iter().take_while(|row| row.depth() > depth).count();
            let (inner, next) = after.split_at(inside);
            rest = next;
            let bought = row.bom_type == "purchased";
            let parts_inside = if bought {
                Vec::new()
            } else if let Some(own) = self
                .contents
                .get(&row.definition)
                .filter(|_| inner.is_empty())
            {
                self.parts(own, 0)
            } else {
                self.parts(inner, depth + 1)
            };
            let some = |value: &String| (!value.trim().is_empty()).then(|| value.trim().to_owned());
            let details = self.details.get(&row.definition).unwrap_or(&Value::Null);
            parts.push(Part {
                number: row.part_number.as_ref().and_then(some),
                name: row
                    .description
                    .as_ref()
                    .and_then(some)
                    .unwrap_or_else(|| row.definition.clone()),
                component: row.definition.clone(),
                revision: row.revision.as_ref().and_then(some),
                drawing_number: details["properties"].as_object().and_then(drawing_number),
                material: some(&row.material).filter(|name| name != NO_MATERIAL),
                finish: some(&row.finish),
                properties: texts(&details["properties"]),
                mass_g: row.mass(),
                bought,
                amount: row.amount(),
                parts: parts_inside,
            });
        }
        parts
    }
}

fn drawing_number(properties: &Map<String, Value>) -> Option<String> {
    properties.iter().find_map(|(name, value)| {
        let name: String = name
            .chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect();
        DRAWING_NUMBER
            .contains(&name.as_str())
            .then(|| text(value))
            .flatten()
    })
}

/// Simulated: the answers SolidCraft 0.76 gave for `examples/conveyor.json`, without running it.
/// `tests/real.py` asks the program itself.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::mapping::{Item, Plan};

    fn recorded(commands: &[Value]) -> Result<Vec<Value>> {
        let known: Vec<Value> =
            serde_json::from_str(include_str!("../tests/recorded/conveyor-3000.json"))
                .map_err(|error| CadError::Answer(error.to_string()))?;
        let answer = |command: &Value| {
            let found = known.iter().find(|entry| {
                entry["command"] == command["command"] && entry["params"] == command["params"]
            });
            found
                .map(|entry| entry["result"].clone())
                .ok_or_else(|| CadError::Answer(command.to_string()))
        };
        commands.iter().map(answer).collect()
    }

    #[allow(clippy::unwrap_used)]
    fn conveyor() -> Assembly {
        let state = State {
            configuration: Some("3000 mm".into()),
            parameters: Vec::new(),
        };
        read(recorded, &state, "conveyor.sc", "conveyor").unwrap()
    }

    fn find<'a>(item: &'a Item, path: &[&str]) -> Option<&'a Item> {
        let Some((sku, rest)) = path.split_first() else {
            return Some(item);
        };
        let inner = item.items.iter().find(|i| i.sku.as_deref() == Some(sku))?;
        find(inner, rest)
    }

    #[test]
    fn quantities_are_per_assembly_and_lengths_follow_the_configuration() {
        let plan = Plan::of(&conveyor());
        assert_eq!(plan.top.sku.as_deref(), Some("CV-3000"));
        assert!(!plan.blocked(), "{:?}", plan.issues);
        for (path, quantity, unit) in [
            (&["CV-RL-400"][..], "9", "EA"),
            (&["CV-RL-400", "6202"], "2", "EA"),
            (&["CV-DR-100", "CV-RL-400"], "1", "EA"),
            (&["BLT-PVC-400"], "6.3", "M"),
            (&["CV-FR-3000", "PR-80X40"], "6", "M"),
            (&["CV-FR-3000", "CV-CM-400"], "6", "EA"),
            (&["ISO-4017-M8X30"], "12", "EA"),
        ] {
            let item = find(&plan.top, path);
            assert_eq!(
                item.map(|i| (i.quantity.to_string(), i.unit)),
                Some((quantity.to_owned(), unit)),
                "{path:?}"
            );
        }
    }

    #[test]
    fn bought_parts_stay_closed_and_references_stay_out() {
        let plan = Plan::of(&conveyor());
        let gearbox = find(&plan.top, &["CV-DR-100", "GBX-050-20"]);
        assert!(gearbox.is_some_and(|item| item.bought && item.items.is_empty()));
        for sku in ["CRATE", "SET-LEG", "GBX-H"] {
            assert!(find(&plan.top, &[sku]).is_none(), "{sku}");
        }
    }

    #[test]
    fn assemblies_weigh_what_is_inside_and_lengths_weigh_per_metre() {
        let plan = Plan::of(&conveyor());
        let mass = |path: &[&str]| find(&plan.top, path).and_then(|item| item.mass_g);
        for (path, grams) in [
            // 80 × 40 mm of steel, two pieces of three metres.
            (&["CV-FR-3000", "PR-80X40"][..], 25_120.0),
            (&["CV-DR-100", "CV-RL-400"], 9_426.341),
            (&["CV-DR-100"], 26_061.394),
        ] {
            assert!(
                mass(path).is_some_and(|mass| (mass - grams).abs() < 0.001),
                "{path:?} {:?}",
                mass(path)
            );
        }
        // The belt has no body, so nobody knows what the whole conveyor weighs.
        assert!(mass(&["BLT-PVC-400"]).is_none() && mass(&[]).is_none());
    }

    #[test]
    fn engineering_facts_come_along_at_every_level() {
        let plan = Plan::of(&conveyor());
        assert_eq!(plan.top.drawing_number.as_deref(), Some("CV-DWG-100"));
        let bracket = find(&plan.top, &["CV-DR-100", "CV-MB-010"]);
        let facts = bracket.map(|item| {
            [
                &item.revision,
                &item.drawing_number,
                &item.material,
                &item.finish,
            ]
            .map(|fact| fact.clone().unwrap_or_default())
        });
        let expected = ["C", "CV-DWG-141", "Steel", "powder coat RAL 5010"].map(str::to_owned);
        assert_eq!(facts, Some(expected));
    }
}
