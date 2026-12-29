//! Drawings and previews: written by SolidCraft into a folder, then kept in the document
//! management of NABS with the article they belong to.
use crate::{
    mapping::{Item, Plan, article_number},
    nabs::{Body, Nabs, NabsError, escape},
    solidcraft::{CadError, SolidCraft, State, command},
    text::Language,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};
use ureq::http::Method;

/// A file made from the design.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Output {
    pub path: PathBuf,
    pub title: String,
    /// The article it belongs to; missing for files that stay on this computer.
    pub sku: Option<String>,
    pub kind: Kind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Drawing,
    Preview,
    /// STEP, GLB and DXF: for a supplier or a viewer, on this computer only.
    Model,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kept {
    New,
    NewVersion,
    Unchanged,
}

/// Writes every drawing as PDF, a picture the model as STEP and GLB, and flat patterns as DXF into `folder`.
pub fn export(
    solidcraft: &SolidCraft,
    design: &Path,
    state: &State,
    plan: &Plan,
    folder: &Path,
) -> Result<Vec<Output>, CadError> {
    fs::create_dir_all(folder).map_err(|source| CadError::File {
        path: folder.to_owned(),
        source,
    })?;
    // SolidCraft runs with paths of its own, so they must not depend on the current folder.
    let folder = fs::canonicalize(folder).map_err(|source| CadError::File {
        path: folder.to_owned(),
        source,
    })?;
    let top = plan.top.sku.clone().unwrap_or_else(|| "design".into());
    let owners = owners(plan);
    let mut outputs = Vec::new();
    let mut commands = state.commands();
    for drawing in solidcraft.choices(design)?.drawings {
        let sku = owners
            .get(&article_number(&drawing.name))
            .cloned()
            .unwrap_or_else(|| top.clone());
        let path = folder.join(format!("{}.pdf", file_name(&drawing.name)));
        commands.push(command(
            "drawing.open",
            json!({ "drawing": drawing.id, "reply": "short" }),
        ));
        commands.push(command(
            "drawing.export",
            json!({ "format": "pdf", "path": path }),
        ));
        commands.push(command("drawing.close", json!({})));
        outputs.push(Output {
            path,
            title: drawing.name,
            sku: Some(sku),
            kind: Kind::Drawing,
        });
    }
    for extension in ["step", "glb"] {
        let path = folder.join(format!("{top}.{extension}"));
        commands.push(command("file.export", json!({ "path": path })));
        outputs.push(Output {
            path,
            title: format!("{top} {}", extension.to_uppercase()),
            sku: None,
            kind: Kind::Model,
        });
    }
    outputs.extend(flat_patterns(solidcraft, design, state, plan, &folder)?);
    // The picture is taken of the saved design in the state that was asked for.
    let shown = folder.join(format!(".{top}.sc"));
    let result = solidcraft
        .run(design, &commands, Some(&shown))
        .and_then(|_| {
            let path = folder.join(format!("{top}.png"));
            solidcraft.picture(&shown, &path)?;
            outputs.push(Output {
                path,
                title: format!("{top} 3D"),
                sku: plan.top.sku.clone(),
                kind: Kind::Preview,
            });
            Ok(outputs)
        });
    let _ = fs::remove_file(&shown);
    result
}

/// Bent sheet metal as DXF, for the laser. SolidCraft does not say which bodies are sheet metal, so
/// this asks for the flat pattern of those with a flange.
fn flat_patterns(
    solidcraft: &SolidCraft,
    design: &Path,
    state: &State,
    plan: &Plan,
    folder: &Path,
) -> Result<Vec<Output>, CadError> {
    let mut commands = state.commands();
    commands.push(command("model.body_features", json!({})));
    let results = solidcraft.run(design, &commands, None)?;
    let bodies = results
        .last()
        .and_then(|result| result["bodies"].as_array());
    let mut outputs = Vec::new();
    for body in bodies.into_iter().flatten() {
        let mut features = body["features"].as_array().into_iter().flatten();
        let bent = features.any(|f| f["name"].as_str().is_some_and(|n| n.contains("Flange")));
        let Some(body) = body["body"].as_str().filter(|_| bent) else {
            continue;
        };
        let name = component_sku(&plan.top, body).unwrap_or(body);
        let path = folder.join(format!("{}.dxf", file_name(name)));
        let mut commands = state.commands();
        commands.push(command(
            "sheet.export_dxf",
            json!({ "body": body, "path": path }),
        ));
        match solidcraft.run(design, &commands, None) {
            Ok(_) => outputs.push(Output {
                path,
                title: format!("{name} DXF"),
                sku: None,
                kind: Kind::Model,
            }),
            // No sheet metal after all.
            Err(CadError::Refused(_)) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(outputs)
}

/// The article of the component a body is named after.
fn component_sku<'a>(item: &'a Item, body: &str) -> Option<&'a str> {
    if item.component == body {
        return item.sku.as_deref();
    }
    item.items
        .iter()
        .find_map(|inner| component_sku(inner, body))
}

/// The folder beside a design for the files made from it: `conveyor-files` for `conveyor.sc`.
pub fn export_folder(design: &Path) -> PathBuf {
    let stem = design.file_stem().unwrap_or_default().to_string_lossy();
    design.with_file_name(format!("{stem}-files"))
}

/// Drawings carry the drawing number or the part number of what they show.
fn owners(plan: &Plan) -> BTreeMap<String, String> {
    fn walk(item: &Item, found: &mut BTreeMap<String, String>) {
        if let Some(sku) = &item.sku {
            found.entry(sku.clone()).or_insert_with(|| sku.clone());
            if let Some(number) = &item.drawing_number {
                found
                    .entry(article_number(number))
                    .or_insert_with(|| sku.clone());
            }
        }
        item.items.iter().for_each(|inner| walk(inner, found));
    }
    let mut found = BTreeMap::new();
    walk(&plan.top, &mut found);
    found
}

fn file_name(name: &str) -> String {
    let name: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || "-_. ".contains(c) {
                c
            } else {
                '_'
            }
        })
        .take(100)
        .collect();
    name.trim_matches(['.', ' ']).to_owned()
}

#[derive(Debug, thiserror::Error)]
pub enum DocumentError {
    #[error(transparent)]
    Nabs(#[from] NabsError),
    #[error("{path}: {source}")]
    File {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("article {0} does not exist in NABS yet; import the assembly first")]
    NoArticle(String),
}

impl DocumentError {
    pub fn text(&self, language: Language) -> String {
        match self {
            Self::Nabs(error) => error.text(language),
            Self::NoArticle(sku) if language == Language::De => format!(
                "Den Artikel {sku} gibt es in NABS noch nicht. Zuerst die Stückliste übernehmen."
            ),
            other => other.to_string(),
        }
    }
}

#[derive(Deserialize)]
struct Stored {
    document_id: String,
    title: String,
    current: Current,
}

#[derive(Deserialize)]
struct Current {
    version: u64,
    file_name: String,
}

/// Keeps a file with its article. The same content is not stored twice; other content becomes the
/// next version, and the earlier ones stay.
pub fn upload(nabs: &Nabs, output: &Output) -> Result<Kept, DocumentError> {
    let failed = |source| DocumentError::File {
        path: output.path.clone(),
        source,
    };
    let sku = output.sku.clone().unwrap_or_default();
    let article = nabs.article(&sku)?.ok_or(DocumentError::NoArticle(sku))?;
    let bytes = fs::read(&output.path).map_err(failed)?;
    let sum: String = Sha256::digest(&bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let name = output
        .path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let media = match output.path.extension().and_then(|end| end.to_str()) {
        Some("pdf") => "application/pdf",
        _ => "image/png",
    };
    let mut command = json!({
        "command_id": uuid::Uuid::new_v4().to_string(),
        "file_name": name, "media_type": media, "size_bytes": bytes.len(), "sha256": sum,
    });
    let kept = match stored(nabs, &article.id, &output.title, &name)? {
        Some(document) => {
            let versions: Value =
                nabs.get(&format!("/v1/documents/{}/versions", document.document_id))?;
            let current = versions
                .as_array()
                .into_iter()
                .flatten()
                .find(|version| version["version"].as_u64() == Some(document.current.version));
            if current.is_some_and(|version| version["sha256"].as_str() == Some(&sum)) {
                return Ok(Kept::Unchanged);
            }
            command["document_id"] = json!(document.document_id);
            command["expected_version"] = json!(document.current.version);
            Kept::NewVersion
        }
        None => {
            let mut document = json!({
                "title": output.title,
                "references": [{ "kind": "article", "id": article.id }],
            });
            if output.kind == Kind::Drawing {
                document["category"] = json!("drawing");
            }
            command["document"] = document;
            Kept::New
        }
    };
    let staged: Value = nabs.post("/v1/documents/uploads", &command)?;
    let id = staged["upload_id"].as_str().unwrap_or_default();
    let path = format!("/v1/documents/uploads/{}", escape(id));
    let _: Value = nabs.call(
        &Method::PUT,
        &format!("{path}/content"),
        &Body::Bytes(&bytes, media),
        None,
    )?;
    let _: Value = nabs.call(
        &Method::POST,
        &format!("{path}/finalize"),
        &Body::None,
        None,
    )?;
    Ok(kept)
}

/// The document an earlier upload made: same article, same title, same file name.
fn stored(
    nabs: &Nabs,
    article: &str,
    title: &str,
    name: &str,
) -> Result<Option<Stored>, NabsError> {
    #[derive(Deserialize)]
    struct Page {
        items: Vec<Stored>,
        next_cursor: Option<String>,
    }
    let first = format!("/v1/documents?entity_kind=article&entity_id={article}&limit=100");
    let mut path = first.clone();
    loop {
        let page: Page = nabs.get(&path)?;
        let found = page
            .items
            .into_iter()
            .find(|document| document.title == title && document.current.file_name == name);
        match (found, page.next_cursor) {
            (Some(document), _) => return Ok(Some(document)),
            (None, Some(cursor)) => path = format!("{first}&cursor={}", escape(&cursor)),
            (None, None) => return Ok(None),
        }
    }
}
