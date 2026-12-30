//! NABS over its published HTTP API, signed in with an API access (client credentials).
use crate::{config::Config, text::Language};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    fs,
    sync::Mutex,
    time::{Duration, Instant},
};
use ureq::{
    Agent, RequestExt,
    http::{Method, Request},
    tls::{Certificate, PemItem, RootCerts, TlsConfig, parse_pem},
};
use uuid::Uuid;

const TIMEOUT: Duration = Duration::from_secs(90);
const ATTEMPTS: u32 = 3;
const MAX_ANSWER: u64 = 16 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum NabsError {
    #[error("{0}")]
    Setup(String),
    /// Nobody answered, or the connection broke.
    #[error("NABS cannot be reached: {0}")]
    Unreachable(String),
    #[error("NABS refused the sign-in ({0})")]
    SignIn(u16),
    #[error("NABS answered {status} {code}: {detail}")]
    Refused {
        status: u16,
        code: String,
        detail: String,
        /// One plain sentence each.
        issues: Vec<String>,
    },
    #[error("NABS sent an answer this version does not understand: {0}")]
    Answer(String),
}

impl NabsError {
    pub fn is_missing(&self) -> bool {
        matches!(self, Self::Refused { status: 404, .. })
    }

    pub fn text(&self, language: Language) -> String {
        let de = language == Language::De;
        match self {
            Self::Unreachable(detail) if de => {
                format!("NABS ist nicht erreichbar. Nichts wurde bestätigt. ({detail})")
            }
            Self::Unreachable(detail) => {
                format!("NABS cannot be reached. Nothing was confirmed. ({detail})")
            }
            Self::SignIn(status) if de => format!(
                "NABS hat die Anmeldung abgelehnt ({status}). Client-ID und Secret des API-Zugangs prüfen."
            ),
            Self::SignIn(status) => format!(
                "NABS refused the sign-in ({status}). Check the client ID and secret of the API access."
            ),
            Self::Refused {
                status: 403,
                detail,
                ..
            } => format!(
                "{} {detail}",
                language.pick(
                    "Der Rolle des API-Zugangs fehlt ein Recht.",
                    "The role of the API access lacks a permission."
                )
            ),
            Self::Refused { code, .. } if code == "draft_exists" => format!(
                "{}{}",
                language.pick(
                    "Jemand bearbeitet einen Entwurf dieser Stückliste in NABS. Dort zuerst freigeben oder verwerfen. Nichts wurde geändert.",
                    "Somebody works on a draft of this bill of materials in NABS. Release or discard it there first. Nothing was changed."
                ),
                self.issues()
            ),
            Self::Refused { code, .. } if code == "sku_exists" => language
                .pick(
                    "Diese Artikelnummer ist schon vergeben. Eine andere wählen oder den vorhandenen Artikel zuordnen.",
                    "This article number is taken. Choose another one, or assign the article that has it."
                )
                .to_owned(),
            Self::Refused { status, detail, .. } => format!(
                "{} ({status}). {detail}{}",
                language.pick("NABS hat abgelehnt", "NABS refused"),
                self.issues()
            ),
            other => other.to_string(),
        }
    }

    fn issues(&self) -> String {
        match self {
            Self::Refused { issues, .. } => issues
                .iter()
                .map(|issue| format!("\n  - {issue}"))
                .collect(),
            _ => String::new(),
        }
    }
}

type Result<T> = std::result::Result<T, NabsError>;

/// The company an API access belongs to.
#[derive(Clone, Debug, Serialize)]
pub struct Company {
    pub tenant: String,
    pub organization: String,
    pub name: Option<String>,
    pub permissions: Vec<String>,
}

struct Token {
    bearer: String,
    until: Instant,
}

pub struct Nabs {
    agent: Agent,
    config: Config,
    token: Mutex<Option<Token>>,
    company: Company,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Article {
    pub id: String,
    pub sku: String,
    pub name: String,
    #[serde(default)]
    pub commercial: Option<Value>,
    #[serde(default)]
    pub current_version: Option<Value>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Found {
    pub id: String,
    pub sku: String,
    pub name: String,
    #[serde(default)]
    pub kind: Option<String>,
}

struct Answer {
    status: u16,
    /// `Content-Location`.
    location: Option<String>,
    bytes: Vec<u8>,
}

/// A body to send, with its media type.
pub enum Body<'a> {
    None,
    Json(&'a Value),
    Bytes(&'a [u8], &'a str),
}

impl Nabs {
    /// Signs in and finds the company of the access.
    pub fn connect(config: &Config) -> Result<Self> {
        let url = config.url.trim_end_matches('/');
        let local = ["http://127.0.0.1", "http://localhost", "http://[::1]"]
            .iter()
            .any(|start| {
                url.strip_prefix(start)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with([':', '/']))
            });
        if !url.starts_with("https://") && !local {
            return Err(NabsError::Setup(
                "the address of NABS must start with https://".into(),
            ));
        }
        let mut builder = Agent::config_builder()
            .timeout_global(Some(TIMEOUT))
            .max_redirects(0)
            .http_status_as_error(false);
        if let Some(path) = &config.ca_file {
            let shown = path.display();
            let pem = fs::read(path).map_err(|e| NabsError::Setup(format!("{shown}: {e}")))?;
            let certificates: Vec<Certificate<'static>> = parse_pem(&pem)
                .filter_map(|item| match item {
                    Ok(PemItem::Certificate(certificate)) => Some(certificate),
                    _ => None,
                })
                .collect();
            if certificates.is_empty() {
                return Err(NabsError::Setup(format!("{shown} holds no certificate")));
            }
            builder = builder.tls_config(
                TlsConfig::builder()
                    .root_certs(RootCerts::new_with_certs(&certificates))
                    .build(),
            );
        }
        let mut nabs = Self {
            agent: builder.build().into(),
            config: Config {
                url: url.to_owned(),
                ..config.clone()
            },
            token: Mutex::new(None),
            company: Company {
                tenant: String::new(),
                organization: String::new(),
                name: None,
                permissions: Vec::new(),
            },
        };
        nabs.company = nabs.find_company()?;
        Ok(nabs)
    }

    pub fn company(&self) -> &Company {
        &self.company
    }

    pub fn url(&self) -> &str {
        &self.config.url
    }

    /// Where people see an assembly and release it.
    pub fn bom_link(&self, sku: &str) -> String {
        format!(
            "{}/manufacturing/boms/article/{}?tenant={}&organization={}",
            self.config.url,
            escape(sku),
            escape(&self.company.tenant),
            escape(&self.company.organization)
        )
    }

    fn find_company(&self) -> Result<Company> {
        #[derive(Deserialize)]
        struct Session {
            grants: Vec<Grant>,
        }
        #[derive(Deserialize)]
        struct Grant {
            tenant_id: String,
            organization_id: String,
            organization_name: Option<String>,
            permissions: Vec<String>,
        }
        let session: Session = self.get("/v1/session")?;
        let mut grants = session.grants.into_iter();
        match (grants.next(), grants.next()) {
            (Some(grant), None) => Ok(Company {
                tenant: grant.tenant_id,
                organization: grant.organization_id,
                name: grant.organization_name,
                permissions: grant.permissions,
            }),
            (None, _) => Err(NabsError::Setup(
                "this API access has no role in any company".into(),
            )),
            _ => Err(NabsError::Setup(
                "use an API access that belongs to one company".into(),
            )),
        }
    }

    fn bearer(&self) -> Result<String> {
        #[derive(Deserialize)]
        struct Answer {
            access_token: String,
            expires_in: u64,
        }
        let mut token = self
            .token
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(token) = &*token
            && token.until > Instant::now()
        {
            return Ok(token.bearer.clone());
        }
        let url = format!(
            "{}/realms/nabs/protocol/openid-connect/token",
            self.config.url
        );
        let form = [
            ("grant_type", "client_credentials"),
            ("client_id", self.config.client_id.as_str()),
            ("client_secret", self.config.client_secret.as_str()),
        ];
        let mut response = self
            .agent
            .post(&url)
            .send_form(form)
            .map_err(|error| NabsError::Unreachable(error.to_string()))?;
        let status = response.status().as_u16();
        if matches!(status, 400 | 401 | 403) {
            return Err(NabsError::SignIn(status));
        }
        if status != 200 {
            return Err(NabsError::Unreachable(format!("sign-in answered {status}")));
        }
        let answer: Answer = response
            .body_mut()
            .read_json()
            .map_err(|error| NabsError::Answer(error.to_string()))?;
        let bearer = format!("Bearer {}", answer.access_token);
        *token = Some(Token {
            bearer: bearer.clone(),
            // Renewed a little early, so it never ends on the way.
            until: Instant::now() + Duration::from_secs(answer.expires_in.saturating_sub(30)),
        });
        Ok(bearer)
    }

    fn once(
        &self,
        method: &Method,
        path: &str,
        body: &Body<'_>,
        key: Option<&str>,
    ) -> Result<Answer> {
        let mut request = Request::builder()
            .method(method.clone())
            .uri(format!("{}{path}", self.config.url))
            .header("Authorization", self.bearer()?)
            .header("Accept", "application/json");
        if !self.company.tenant.is_empty() {
            request = request
                .header("X-Nabs-Tenant", &self.company.tenant)
                .header("X-Nabs-Organization", &self.company.organization);
        }
        if path.contains("/classification") {
            // Without these NABS leaves out what older programs do not know.
            request = request
                .header("X-Nabs-Classification-Types", "boolean")
                .header("X-Nabs-Classification-Constraints", "numeric-range")
                .header("X-Nabs-Classification-Multi-Select", "true");
        }
        if let Some(key) = key {
            request = request.header("Idempotency-Key", key);
        }
        let (bytes, media) = match body {
            Body::None => (Vec::new(), None),
            Body::Json(value) => (value.to_string().into_bytes(), Some("application/json")),
            Body::Bytes(bytes, media) => (bytes.to_vec(), Some(*media)),
        };
        if let Some(media) = media {
            request = request.header("Content-Type", media);
        }
        let failed = |error: ureq::Error| NabsError::Unreachable(error.to_string());
        let built = |error: ureq::http::Error| NabsError::Setup(error.to_string());
        let mut response = if media.is_some() {
            request
                .body(bytes)
                .map_err(built)?
                .with_agent(&self.agent)
                .run()
        } else {
            request
                .body(())
                .map_err(built)?
                .with_agent(&self.agent)
                .run()
        }
        .map_err(failed)?;
        let status = response.status().as_u16();
        let location = response
            .headers()
            .get("content-location")
            .and_then(|place| place.to_str().ok().map(str::to_owned));
        let bytes = response
            .body_mut()
            .with_config()
            .limit(MAX_ANSWER)
            .read_to_vec()
            .map_err(failed)?;
        Ok(Answer {
            status,
            location,
            bytes,
        })
    }

    /// Sends a request that is safe to repeat: a read, or a command NABS recognises again by its
    /// key. A broken connection or a busy service is tried again; a refusal never is.
    pub fn call<T: DeserializeOwned>(
        &self,
        method: &Method,
        path: &str,
        body: &Body<'_>,
        key: Option<&str>,
    ) -> Result<T> {
        Ok(self.send(method, path, body, key)?.0)
    }

    /// A read, with the place NABS names for exactly this state.
    pub fn located<T: DeserializeOwned>(&self, path: &str) -> Result<(T, Option<String>)> {
        self.send(&Method::GET, path, &Body::None, None)
    }

    fn send<T: DeserializeOwned>(
        &self,
        method: &Method,
        path: &str,
        body: &Body<'_>,
        key: Option<&str>,
    ) -> Result<(T, Option<String>)> {
        let mut attempt = 1;
        loop {
            let result = self.once(method, path, body, key);
            let again = matches!(
                &result,
                Err(NabsError::Unreachable(_))
                    | Ok(Answer {
                        status: 502..=504,
                        ..
                    })
            );
            if again && attempt < ATTEMPTS {
                std::thread::sleep(Duration::from_millis(500 * u64::from(attempt)));
                attempt += 1;
                continue;
            }
            let Answer {
                status,
                location,
                bytes,
            } = result?;
            if !(200..300).contains(&status) {
                return Err(refused(status, &bytes));
            }
            let bytes = if bytes.is_empty() {
                b"null"
            } else {
                &bytes[..]
            };
            return serde_json::from_slice(bytes)
                .map(|value| (value, location))
                .map_err(|error| NabsError::Answer(format!("{path}: {error}")));
        }
    }

    pub fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        self.call(&Method::GET, path, &Body::None, None)
    }

    pub fn post<T: DeserializeOwned>(&self, path: &str, body: &Value) -> Result<T> {
        self.call(&Method::POST, path, &Body::Json(body), None)
    }

    /// The same, with nothing instead of a 404.
    pub fn find<T: DeserializeOwned>(&self, path: &str) -> Result<Option<T>> {
        match self.get(path) {
            Ok(found) => Ok(Some(found)),
            Err(error) if error.is_missing() => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub fn article(&self, sku: &str) -> Result<Option<Article>> {
        self.find(&format!("/v1/articles:find-by-sku?sku={}", escape(sku)))
    }

    pub fn search(&self, text: &str) -> Result<Vec<Found>> {
        #[derive(Deserialize)]
        struct Page {
            items: Vec<Found>,
        }
        let page: Page = self.post(
            "/v1/articles:search-page",
            &json!({ "query": text.trim(), "limit": 25 }),
        )?;
        Ok(page.items)
    }

    /// A new key for one decision of a person. The same key goes with every repetition of it, so
    /// a lost answer never imports twice.
    pub fn new_key() -> String {
        format!("solidcraft-{}", Uuid::new_v4())
    }
}

fn refused(status: u16, bytes: &[u8]) -> NabsError {
    let problem: Value = serde_json::from_slice(bytes).unwrap_or(Value::Null);
    let text = |key: &str| problem[key].as_str().map(str::to_owned);
    NabsError::Refused {
        status,
        code: text("code").unwrap_or_default(),
        detail: text("detail").or_else(|| text("title")).unwrap_or_default(),
        issues: problem["issues"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|issue| issue["detail"].as_str().map(str::to_owned))
            .collect(),
    }
}

/// A value for a query or path.
pub fn escape(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                char::from(byte).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}
