//! One small file: where NABS is, and the API access an administrator created for it.
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

use crate::text::Language;

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// The address people open NABS with, such as `https://erp.example.com`.
    pub url: String,
    pub client_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub client_secret: String,
    /// A PEM file, when NABS has a certificate of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ca_file: Option<PathBuf>,
    /// `solidcraft-cli`, when it is not on the PATH.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub solidcraft: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<Language>,
}

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("url", &self.url)
            .field("client_id", &self.client_id)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("{path}: {source}")]
    File { path: PathBuf, source: io::Error },
    #[error("{path}: {detail}")]
    Content { path: PathBuf, detail: String },
    #[error("no home folder to keep the settings in; name a file with --config")]
    NoHome,
}

impl Config {
    /// `solidcraft-connector/connector.toml` in the user's settings folder.
    pub fn default_path() -> Result<PathBuf, ConfigError> {
        let set = |name| {
            std::env::var_os(name)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let folder = if cfg!(windows) {
            set("APPDATA")
        } else if cfg!(target_os = "macos") {
            set("HOME").map(|home| home.join("Library/Application Support"))
        } else {
            set("XDG_CONFIG_HOME").or_else(|| set("HOME").map(|home| home.join(".config")))
        };
        Ok(folder
            .ok_or(ConfigError::NoHome)?
            .join("solidcraft-connector")
            .join("connector.toml"))
    }

    /// The file, or nothing when there is none yet. `NABS_CLIENT_SECRET` wins over the secret in
    /// the file.
    pub fn load(path: &Path) -> Result<Option<Self>, ConfigError> {
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(source) => {
                return Err(ConfigError::File {
                    path: path.to_owned(),
                    source,
                });
            }
        };
        let mut config: Self = toml::from_str(&text).map_err(|error| ConfigError::Content {
            path: path.to_owned(),
            // The full message quotes the line, which could be the one with the secret.
            detail: error.message().to_owned(),
        })?;
        if let Ok(secret) = std::env::var("NABS_CLIENT_SECRET")
            && !secret.is_empty()
        {
            config.client_secret = secret;
        }
        Ok(Some(config))
    }

    /// Writes the file so that only the user can read it.
    pub fn save(&self, path: &Path) -> Result<(), ConfigError> {
        let failed = |source| ConfigError::File {
            path: path.to_owned(),
            source,
        };
        let folder = path.parent().unwrap_or(Path::new("."));
        fs::create_dir_all(folder).map_err(failed)?;
        let text = toml::to_string(self).map_err(|error| ConfigError::Content {
            path: path.to_owned(),
            detail: error.to_string(),
        })?;
        // A temporary file is private from the start and replaces the old one whole.
        let mut file = tempfile::NamedTempFile::new_in(folder).map_err(failed)?;
        io::Write::write_all(&mut file, text.as_bytes()).map_err(failed)?;
        file.persist(path).map_err(|error| failed(error.error))?;
        Ok(())
    }
}
