//! A small window in the browser, served to this computer only. It calls the same functions as
//! the command line and holds nothing but the connection.
use crate::{
    config::Config,
    costs::{costs, impact},
    documents::{Kind, export, export_folder, upload},
    mapping::Plan,
    nabs::{Nabs, NabsError},
    solidcraft::{SolidCraft, State},
    sync::{compare, create_article, import, preview, where_used},
    text::Language,
};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    error::Error,
    fs, io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex, PoisonError},
};
use tiny_http::{Header, Method, Request, Response, Server};

const PAGE: &str = include_str!("window.html");
const MAX_REQUEST: u64 = 64 * 1024;
const WORKERS: usize = 4;
const MAX_DEPTH: usize = 4;

struct Window {
    folder: PathBuf,
    path: PathBuf,
    /// Only the page this program opened knows it, so no other page can call the functions.
    token: String,
    host: String,
    link: Mutex<Link>,
}

struct Link {
    config: Option<Config>,
    nabs: Option<Arc<Nabs>>,
    language: Language,
}

/// Every request names what it needs; the rest stays empty.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Ask {
    design: String,
    #[serde(flatten)]
    state: State,
    then: Option<State>,
    digest: String,
    key: String,
    text: String,
    component: String,
    sku: String,
    name: String,
    url: String,
    client_id: String,
    client_secret: String,
    ca_file: String,
    language: Option<Language>,
}

type Answer = Result<Value, Box<dyn Error>>;

/// Runs until the program is stopped.
pub fn serve(
    folder: &Path,
    path: PathBuf,
    config: Option<Config>,
    language: Language,
    browser: bool,
) -> Result<(), Box<dyn Error>> {
    let folder = fs::canonicalize(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let server = Server::http("127.0.0.1:0").map_err(|error| error.to_string())?;
    let host = server.server_addr().to_string();
    let window = Window {
        folder,
        path,
        token: uuid::Uuid::new_v4().simple().to_string(),
        host,
        link: Mutex::new(Link {
            config,
            nabs: None,
            language,
        }),
    };
    // The part after # never leaves the browser.
    let address = format!("http://{}/#{}", window.host, window.token);
    println!("{address}");
    if browser {
        open_browser(&address);
    }
    std::thread::scope(|scope| {
        for _ in 0..WORKERS {
            scope.spawn(|| {
                while let Ok(request) = server.recv() {
                    // The browser went away; there is nobody to tell.
                    let _ = window.handle(request);
                }
            });
        }
    });
    Ok(())
}

fn open_browser(address: &str) {
    let mut command = if cfg!(target_os = "macos") {
        Command::new("open")
    } else if cfg!(windows) {
        let mut command = Command::new("rundll32");
        command.arg("url.dll,FileProtocolHandler");
        command
    } else {
        Command::new("xdg-open")
    };
    // The address is printed too, for a computer without one.
    let _ = command
        .arg(address)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

fn header(request: &Request, name: &'static str) -> Option<String> {
    let found = request.headers().iter().find(|h| h.field.equiv(name))?;
    Some(found.value.as_str().to_owned())
}

impl Window {
    fn handle(&self, mut request: Request) -> io::Result<()> {
        // Another name for this address would be a page from elsewhere.
        if header(&request, "Host").as_deref() != Some(&self.host) {
            return request.respond(Response::empty(403));
        }
        if *request.method() == Method::Get && request.url() == "/" {
            let mut response = Response::from_string(PAGE);
            for (name, value) in [
                ("Content-Type", "text/html; charset=utf-8"),
                (
                    "Content-Security-Policy",
                    "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; connect-src 'self'; img-src data:; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
                ),
                ("Referrer-Policy", "no-referrer"),
                ("Cache-Control", "no-store"),
            ] {
                if let Ok(header) = Header::from_bytes(name, value) {
                    response.add_header(header);
                }
            }
            return request.respond(response);
        }
        if *request.method() != Method::Post
            || header(&request, "X-Connector-Token").as_deref() != Some(&self.token)
        {
            return request.respond(Response::empty(403));
        }
        let mut text = String::new();
        let read = io::Read::read_to_string(
            &mut io::Read::take(request.as_reader(), MAX_REQUEST),
            &mut text,
        );
        let path = request.url().to_owned();
        let answer = read
            .map_err(Into::into)
            .and_then(|_| Ok(serde_json::from_str::<Ask>(&text)?))
            .and_then(|ask| self.answer(&path, ask));
        let (status, body) = match answer {
            Ok(value) => (200, value),
            Err(error) => {
                let text = match error.downcast_ref::<NabsError>() {
                    Some(error) => error.text(self.language()),
                    None => error.to_string(),
                };
                (422, json!({ "error": text }))
            }
        };
        let mut response = Response::from_string(body.to_string()).with_status_code(status);
        if let Ok(header) = Header::from_bytes("Content-Type", "application/json") {
            response.add_header(header);
        }
        request.respond(response)
    }

    fn link(&self) -> std::sync::MutexGuard<'_, Link> {
        self.link.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn language(&self) -> Language {
        self.link().language
    }

    fn say(&self, de: &'static str, en: &'static str) -> &'static str {
        self.language().pick(de, en)
    }

    fn nabs(&self) -> Result<Arc<Nabs>, Box<dyn Error>> {
        let missing = self.say(
            "Noch nicht mit NABS verbunden.",
            "Not connected to NABS yet.",
        );
        let mut link = self.link();
        if let Some(nabs) = &link.nabs {
            return Ok(Arc::clone(nabs));
        }
        let nabs = Arc::new(Nabs::connect(link.config.as_ref().ok_or(missing)?)?);
        link.nabs = Some(Arc::clone(&nabs));
        Ok(nabs)
    }

    fn solidcraft(&self) -> SolidCraft {
        SolidCraft::new(
            self.link()
                .config
                .as_ref()
                .and_then(|c| c.solidcraft.as_deref()),
        )
    }

    /// Only designs from the list: the page never names a path of its own.
    fn design(&self, name: &str) -> Result<PathBuf, Box<dyn Error>> {
        let missing = self.say(
            "Diese Konstruktion gibt es nicht.",
            "There is no such design.",
        );
        let known = self.designs().contains(name);
        known
            .then(|| self.folder.join(name))
            .ok_or_else(|| missing.into())
    }

    fn designs(&self) -> BTreeSet<String> {
        fn walk(folder: &Path, root: &Path, depth: usize, found: &mut BTreeSet<String>) {
            for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
                let (path, name) = (entry.path(), entry.file_name());
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                if name.to_string_lossy().starts_with('.') {
                    continue;
                }
                if kind.is_dir() && depth < MAX_DEPTH {
                    walk(&path, root, depth + 1, found);
                } else if kind.is_file()
                    && path
                        .extension()
                        .is_some_and(|end| end.eq_ignore_ascii_case("sc"))
                    && let Some(name) = path.strip_prefix(root).ok().and_then(Path::to_str)
                {
                    found.insert(name.to_owned());
                }
            }
        }
        let mut found = BTreeSet::new();
        walk(&self.folder, &self.folder, 0, &mut found);
        found
    }

    fn plan(&self, ask: &Ask, state: &State) -> Result<Plan, Box<dyn Error>> {
        let design = self.design(&ask.design)?;
        Ok(Plan::of(&self.solidcraft().read(&design, state)?))
    }

    /// A plan that can be sent; the first open point otherwise.
    fn ready(&self, ask: &Ask, state: &State) -> Result<Plan, Box<dyn Error>> {
        let plan = self.plan(ask, state)?;
        match plan.issues.iter().find(|issue| issue.blocks()) {
            Some(issue) => Err(issue.text(self.language()).into()),
            None => Ok(plan),
        }
    }

    fn answer(&self, path: &str, ask: Ask) -> Answer {
        match path {
            "/api/start" => {
                if let Some(language) = ask.language {
                    self.link().language = language;
                }
                let nabs = self.link().config.is_some().then(|| self.nabs());
                let (company, error) = match nabs {
                    None => (None, None),
                    Some(Ok(nabs)) => (Some(nabs.company().clone()), None),
                    Some(Err(error)) => {
                        let text = match error.downcast_ref::<NabsError>() {
                            Some(error) => error.text(self.language()),
                            None => error.to_string(),
                        };
                        (None, Some(text))
                    }
                };
                let config = self.link().config.clone().unwrap_or_default();
                Ok(json!({
                    "language": self.language().code(), "folder": self.folder,
                    "designs": self.designs(), "company": company, "error": error,
                    "url": config.url, "client_id": config.client_id,
                }))
            }
            "/api/connect" => self.connect(ask),
            "/api/design" => {
                let design = self.design(&ask.design)?;
                Ok(serde_json::to_value(self.solidcraft().choices(&design)?)?)
            }
            "/api/bom" => {
                let plan = self.plan(&ask, &ask.state)?;
                let issues: Vec<Value> = plan
                    .issues
                    .iter()
                    .map(|issue| {
                        json!({ "blocks": issue.blocks(), "text": issue.text(self.language()) })
                    })
                    .collect();
                let connected = self.link().config.is_some();
                let report = if connected && !plan.blocked() {
                    Some(preview(self.nabs()?.as_ref(), &plan)?)
                } else {
                    None
                };
                Ok(json!({
                    "top": plan.top, "issues": issues, "report": report, "digest": digest(&plan),
                }))
            }
            "/api/import" => {
                let plan = self.ready(&ask, &ask.state)?;
                if digest(&plan) != ask.digest {
                    return Err(self
                        .say(
                            "Die Konstruktion wurde seit der Vorschau geändert. Bitte neu laden und noch einmal prüfen.",
                            "The design was changed since the preview. Load it again and have another look.",
                        )
                        .into());
                }
                let nabs = self.nabs()?;
                let report = import(&nabs, &plan, &ask.key)?;
                let link = nabs.bom_link(plan.top.sku.as_deref().unwrap_or_default());
                Ok(json!({ "report": report, "link": link }))
            }
            "/api/compare" => {
                let plan = self.plan(&ask, &ask.state)?;
                Ok(serde_json::to_value(compare(
                    self.nabs()?.as_ref(),
                    &plan,
                )?)?)
            }
            "/api/costs" => {
                let plan = self.ready(&ask, &ask.state)?;
                let nabs = self.nabs()?;
                match &ask.then {
                    None => Ok(json!({ "after": costs(&nabs, &plan)? })),
                    Some(then) => {
                        let changed = self.ready(&ask, then)?;
                        Ok(serde_json::to_value(impact(&nabs, &plan, &changed)?)?)
                    }
                }
            }
            "/api/documents" => self.documents(&ask),
            "/api/search" => Ok(serde_json::to_value(self.nabs()?.search(&ask.text)?)?),
            "/api/where-used" => Ok(serde_json::to_value(where_used(
                self.nabs()?.as_ref(),
                &ask.sku,
            )?)?),
            "/api/assign" => {
                let design = self.design(&ask.design)?;
                let nabs = self.nabs()?;
                let article = if ask.name.is_empty() {
                    nabs.article(&ask.sku)?.ok_or_else(|| {
                        self.say("Diesen Artikel gibt es nicht.", "There is no such article.")
                    })?
                } else {
                    create_article(&nabs, &ask.sku, &ask.name)?
                };
                self.solidcraft()
                    .assign(&design, &ask.component, &article.sku, &article.id)?;
                Ok(serde_json::to_value(article)?)
            }
            _ => Err("unknown".into()),
        }
    }

    fn connect(&self, ask: Ask) -> Answer {
        let old = self.link().config.clone().unwrap_or_default();
        let same = old.url == ask.url && old.client_id == ask.client_id;
        let config = Config {
            // An empty field keeps the secret, but only for the same access.
            client_secret: if ask.client_secret.is_empty() && same {
                old.client_secret
            } else {
                ask.client_secret
            },
            ca_file: if ask.ca_file.is_empty() {
                old.ca_file.filter(|_| same)
            } else {
                Some(ask.ca_file.into())
            },
            url: ask.url,
            client_id: ask.client_id,
            solidcraft: old.solidcraft,
            language: Some(self.language()),
        };
        let nabs = Arc::new(Nabs::connect(&config)?);
        config.save(&self.path)?;
        let company = json!(nabs.company());
        let mut link = self.link();
        link.config = Some(config);
        link.nabs = Some(nabs);
        Ok(company)
    }

    fn documents(&self, ask: &Ask) -> Answer {
        let plan = self.ready(ask, &ask.state)?;
        let nabs = self.nabs()?;
        let design = self.design(&ask.design)?;
        let outputs = export(
            &self.solidcraft(),
            &design,
            &ask.state,
            &plan,
            &export_folder(&design),
        )?;
        outputs
            .iter()
            .map(|output| {
                let kept = if output.kind == Kind::Model {
                    None
                } else {
                    Some(upload(&nabs, output)?)
                };
                Ok(json!({ "file": output, "nabs": kept }))
            })
            .collect()
    }
}

/// Stands for exactly what would be sent.
fn digest(plan: &Plan) -> String {
    let body = plan.import().unwrap_or(Value::Null).to_string();
    Sha256::digest(body.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
