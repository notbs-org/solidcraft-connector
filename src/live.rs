//! The SolidCraft window that is open right now, over its control channel: a connection on this
//! computer that a person turns on in SolidCraft. The same commands as in `solidcraft.rs`, on the
//! design as it is, saved or not.
use crate::{
    cad::Assembly,
    solidcraft::{ARTICLE_KEY, CadError, State, command, read},
    text::Language,
};
use serde_json::{Map, Value, json};
use std::{
    cell::RefCell,
    collections::{BTreeMap, VecDeque},
    fs,
    io::{self, BufRead, BufReader, Write},
    net::{Ipv4Addr, SocketAddr, TcpStream},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const PANEL: &str = "nabs";
/// A long evaluation in SolidCraft keeps an answer waiting.
const PATIENCE: Duration = Duration::from_secs(60);
const TICK: Duration = Duration::from_millis(150);

type Result<T> = std::result::Result<T, CadError>;

pub struct Live {
    channel: RefCell<Channel>,
}

struct Channel {
    reader: BufReader<TcpStream>,
    /// The part of a line that has arrived.
    line: Vec<u8>,
    next: u64,
    events: VecDeque<Value>,
}

fn lost(error: impl ToString) -> CadError {
    CadError::Lost(error.to_string())
}

/// Where SolidCraft leaves the port and the key of each launch, readable only by the user.
fn control_folder() -> Option<PathBuf> {
    let set = |name| {
        std::env::var_os(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    if let Some(folder) = set("SOLIDCRAFT_CONTROL_DIR") {
        return Some(folder);
    }
    let data = if cfg!(windows) {
        set("LOCALAPPDATA")?.join("SolidCraft")
    } else if cfg!(target_os = "macos") {
        set("HOME")?.join("Library/Application Support/SolidCraft")
    } else {
        set("XDG_DATA_HOME")
            .or_else(|| Some(set("HOME")?.join(".local/share")))?
            .join("solidcraft")
    };
    Some(data.join("control"))
}

impl Live {
    /// The window started last; nothing when none is open or it lets no program connect.
    pub fn find() -> Result<Option<Self>> {
        control_folder().map_or(Ok(None), |folder| Self::at(&folder))
    }

    /// The window that left its port and key in this folder.
    pub fn at(folder: &Path) -> Result<Option<Self>> {
        let Ok(port) = fs::read_to_string(folder.join("current.port")) else {
            return Ok(None);
        };
        let Ok(port) = port.trim().parse::<u16>() else {
            return Ok(None);
        };
        let Ok(token) = fs::read_to_string(folder.join(format!("{port}.token"))) else {
            return Ok(None);
        };
        // Files of a window that crashed stay behind; then nobody listens.
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let Ok(stream) = TcpStream::connect_timeout(&address, Duration::from_secs(2)) else {
            return Ok(None);
        };
        stream.set_read_timeout(Some(TICK)).map_err(lost)?;
        stream.set_nodelay(true).map_err(lost)?;
        let live = Self {
            channel: RefCell::new(Channel {
                reader: BufReader::new(stream),
                line: Vec::new(),
                next: 0,
                events: VecDeque::new(),
            }),
        };
        live.channel
            .borrow_mut()
            .ask("control.subscribe", &json!({}), Some(token.trim()))?;
        Ok(Some(live))
    }

    fn ask(&self, method: &str, params: &Value) -> Result<Value> {
        self.channel.borrow_mut().ask(method, params, None)
    }

    pub(crate) fn run(&self, name: &str, params: Value) -> Result<Value> {
        self.ask("engine.execute", &command(name, params))
    }

    /// Waits a moment and says whether the design changed or another one is in front. While a
    /// person still drags something, nothing has changed yet.
    pub fn changed(&self) -> Result<bool> {
        let mut channel = self.channel.borrow_mut();
        if channel.events.is_empty()
            && let Some(event) = channel.receive()?
        {
            channel.events.push_back(event);
        }
        let changed = channel.events.iter().any(|event| {
            event["event"] != "design.saved" && event["params"]["in_progress"] != true
        });
        channel.events.clear();
        Ok(changed)
    }

    /// Which design is in front.
    pub fn design(&self) -> Result<String> {
        let answer = self.ask("document.revision", &json!({}))?;
        Ok(answer["document_id"].as_str().unwrap_or_default().into())
    }

    /// The design as it is now.
    pub fn read(&self) -> Result<Assembly> {
        let open = self.ask("ui.documents", &json!({}))?;
        let active = usize::try_from(open["active"].as_u64().unwrap_or(0)).unwrap_or(0);
        let name = open["documents"][active]["name"]
            .as_str()
            .unwrap_or_default();
        let ask = |commands: &[Value]| {
            // One request, so nobody changes the design between two answers.
            let answer = self.ask("engine.batch", &json!({ "commands": commands }))?;
            if let Some(error) = answer["failed"]["error"].as_str() {
                return Err(CadError::Refused(error.to_owned()));
            }
            match answer["results"].as_array() {
                Some(results) if results.len() == commands.len() => Ok(results.clone()),
                _ => Err(CadError::Answer("no results".into())),
            }
        };
        read(ask, &State::default(), name, name)
    }

    /// Writes free properties into a component (`root` is the design itself), as one step a person
    /// can undo. Saving stays with the person.
    pub fn set_properties(
        &self,
        component: &str,
        properties: &BTreeMap<String, String>,
    ) -> Result<()> {
        if component != "root" {
            let set = json!({ "component": component, "properties": properties });
            return self.run("component.metadata.set", set).map(drop);
        }
        let known = self.run("document.metadata", json!({}))?;
        let field = |value: &Value| value.as_object().cloned().unwrap_or_default();
        let mut article: Map<String, Value> = field(&known["metadata"][ARTICLE_KEY]);
        let mut all = field(&article.remove("properties").unwrap_or_default());
        all.extend(properties.iter().map(|(k, v)| (k.clone(), json!(v))));
        article.insert("properties".into(), Value::Object(all));
        let set = json!({ "key": ARTICLE_KEY, "value": article });
        self.run("document.metadata.set", set).map(drop)
    }

    /// Gives a component another article, as one step a person can undo. Its shape stays.
    pub fn assign(&self, component: &str, sku: &str, id: &str) -> Result<()> {
        let known = self.run("component.metadata", json!({ "component": component }))?;
        // Keeps what stands beside the reference.
        let mut reference = known["metadata"][ARTICLE_KEY]
            .as_object()
            .cloned()
            .unwrap_or_default();
        reference.insert("sku".into(), json!(sku));
        reference.insert("id".into(), json!(id));
        let values = json!({ ARTICLE_KEY: reference });
        let set = json!({ "component": component, "part_number": sku, "values": values });
        self.run("component.metadata.set", set).map(drop)
    }
}

/// The panel this program brings along.
pub struct Panel {
    approval: String,
}

impl Live {
    /// The panel as this program has it, or nothing when a person has to allow it first.
    pub fn panel(&self, language: Language) -> Result<Option<Panel>> {
        let folder = tempfile::tempdir().map_err(lost)?;
        let package = package(folder.path(), language)?;
        let ours = self.run("plugin.check", json!({ "path": package }))?;
        let shared = requests()?;
        let grants = self.run("plugin.grants", json!({}))?;
        let approval = ours["approval"].as_str().unwrap_or_default();
        let current = grants["grants"].as_array().into_iter().flatten().any(|g| {
            g["id"] == PANEL
                && g["status"] == "current"
                && g["package_hash"] == approval
                && g["folders"][0]["folder"].as_str().map(plain) == shared.to_str().map(plain)
        });
        Ok(current.then(|| Panel {
            approval: approval.to_owned(),
        }))
    }

    /// Puts the panel into SolidCraft. It may write into one folder of the connector, nothing else.
    pub fn install(&self, language: Language) -> Result<()> {
        let folder = tempfile::tempdir().map_err(lost)?;
        let package = package(folder.path(), language)?;
        let shared = requests()?;
        let grant = json!({ "name": "connector", "path": shared, "read": false, "write": true });
        self.run(
            "plugin.install",
            json!({
                "path": package,
                "replace": true,
                "approve": { "command_groups": [], "folders": [grant] },
            }),
        )
        .map(drop)
    }

    pub fn show(&self, panel: &Panel, cells: &Map<String, Value>) -> Result<()> {
        let params = json!({ "approval": panel.approval, "params": { "cells": cells } });
        self.run("nabs.show", params).map(drop)
    }
}

/// The package SolidCraft installs, written into `folder`.
fn package(folder: &Path, language: Language) -> Result<PathBuf> {
    let (manifest, module): (&str, &[u8]) = match language {
        Language::De => (
            include_str!(concat!(env!("OUT_DIR"), "/panel-de.json")),
            include_bytes!(concat!(env!("OUT_DIR"), "/panel-de.wasm")),
        ),
        Language::En => (
            include_str!(concat!(env!("OUT_DIR"), "/panel-en.json")),
            include_bytes!(concat!(env!("OUT_DIR"), "/panel-en.wasm")),
        ),
    };
    let path = folder.join("nabs.zip");
    let write = || -> zip::result::ZipResult<()> {
        let mut archive = zip::ZipWriter::new(fs::File::create(&path)?);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        archive.start_file("nabs/plugin.json", options)?;
        archive.write_all(manifest.as_bytes())?;
        archive.start_file("nabs/nabs.wasm", options)?;
        archive.write_all(module)?;
        archive.finish().map(drop)
    };
    write().map_err(lost)?;
    Ok(path)
}

/// The folder the panel leaves clicks in.
fn requests() -> Result<PathBuf> {
    let settings = crate::config::Config::default_path().map_err(lost)?;
    let folder = settings.with_file_name("panel");
    fs::create_dir_all(&folder).map_err(|source| CadError::File {
        path: folder.clone(),
        source,
    })?;
    // SolidCraft follows no links.
    let folder = fs::canonicalize(&folder).map_err(lost)?;
    Ok(folder
        .to_str()
        .map(plain)
        .map_or(folder.clone(), PathBuf::from))
}

/// Windows puts this before a path it has looked up; people and other programs leave it out.
fn plain(path: &str) -> &str {
    path.strip_prefix(r"\\?\").unwrap_or(path)
}

/// What people did in the panel since the last time, oldest first.
pub fn clicks() -> Result<Vec<Value>> {
    let folder = requests()?;
    let mut files: Vec<PathBuf> = fs::read_dir(&folder)
        .map_err(lost)?
        .filter_map(|entry| Some(entry.ok()?.path()))
        // SolidCraft writes beside the name first.
        .filter(|path| path.extension().is_some_and(|end| end == "json"))
        .collect();
    files.sort();
    let mut clicks = Vec::new();
    for file in files {
        let text = fs::read_to_string(&file).map_err(lost)?;
        fs::remove_file(&file).map_err(lost)?;
        clicks.extend(serde_json::from_str::<Value>(&text));
    }
    Ok(clicks)
}

impl Channel {
    fn ask(&mut self, method: &str, params: &Value, token: Option<&str>) -> Result<Value> {
        self.next += 1;
        let mut request = json!({ "id": self.next, "method": method, "params": params });
        if let Some(token) = token {
            request["token"] = json!(token);
        }
        let line = format!("{request}\n");
        self.reader
            .get_mut()
            .write_all(line.as_bytes())
            .map_err(lost)?;
        let until = Instant::now() + PATIENCE;
        while Instant::now() < until {
            let Some(mut answer) = self.receive()? else {
                continue;
            };
            if answer["id"] != self.next {
                if answer["event"].is_string() {
                    self.events.push_back(answer);
                }
                continue;
            }
            if answer["ok"] == true {
                return Ok(answer["result"].take());
            }
            let why = answer["error"].as_str().unwrap_or_default();
            return Err(CadError::Refused(why.to_owned()));
        }
        Err(lost("no answer"))
    }

    /// The next line, or nothing when none came in a moment.
    fn receive(&mut self) -> Result<Option<Value>> {
        match self.reader.read_until(b'\n', &mut self.line) {
            Ok(_) if self.line.ends_with(b"\n") => {
                let line = std::mem::take(&mut self.line);
                serde_json::from_slice(&line)
                    .map(Some)
                    .map_err(|error| CadError::Answer(error.to_string()))
            }
            Ok(_) => Err(lost("closed")),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock
                        | io::ErrorKind::TimedOut
                        | io::ErrorKind::Interrupted
                ) =>
            {
                Ok(None)
            }
            Err(error) => Err(lost(error)),
        }
    }
}
