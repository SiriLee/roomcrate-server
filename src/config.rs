use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use ipnet::IpNet;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use url::Url;

/// Room lifetime is fixed and cannot be configured.
pub const ROOM_TTL_SECS: u64 = 24 * 60 * 60;

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("failed to read config file {path}: {source}")]
    Read {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid TOML configuration: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("invalid configuration: {0}")]
    Invalid(String),
    #[error("invalid limit value: {0}")]
    InvalidLimit(String),
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileConfig {
    listen: SocketAddr,
    data_dir: PathBuf,
    admin_socket: PathBuf,
    #[serde(default)]
    static_dir: Option<PathBuf>,
    #[serde(default)]
    cors_origins: Vec<String>,
    #[serde(default)]
    trusted_proxies: Vec<String>,
    #[serde(default = "default_log_level")]
    log_level: String,
    #[serde(default)]
    limits: Limits,
}

fn default_log_level() -> String {
    "info".to_owned()
}

#[derive(Debug, Clone)]
pub struct Config {
    pub listen: SocketAddr,
    pub data_dir: PathBuf,
    pub admin_socket: PathBuf,
    pub static_dir: Option<PathBuf>,
    pub cors_origins: Vec<String>,
    pub trusted_proxies: Vec<IpNet>,
    pub log_level: String,
    pub limits: Limits,
}

impl Config {
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        let text = fs::read_to_string(path).map_err(|source| ConfigError::Read {
            path: path.to_owned(),
            source,
        })?;
        Self::from_toml_str(&text)
    }

    pub fn from_toml_str(text: &str) -> Result<Self, ConfigError> {
        let file: FileConfig = toml::from_str(text)?;
        let log_level = normalize_log_level(&file.log_level)?;
        let cors_origins = file
            .cors_origins
            .iter()
            .map(|origin| normalize_origin(origin))
            .collect::<Result<Vec<_>, _>>()?;
        let trusted_proxies = file
            .trusted_proxies
            .iter()
            .map(|cidr| {
                cidr.parse::<IpNet>().map_err(|error| {
                    ConfigError::Invalid(format!("invalid trusted proxy CIDR {cidr:?}: {error}"))
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        file.limits.validate()?;

        Ok(Self {
            listen: file.listen,
            data_dir: file.data_dir,
            admin_socket: file.admin_socket,
            static_dir: file.static_dir,
            cors_origins,
            trusted_proxies,
            log_level,
            limits: file.limits,
        })
    }

    /// Validate filesystem paths that only the daemon needs.
    pub fn validate_serve_paths(&self) -> Result<(), ConfigError> {
        if let Some(dir) = &self.static_dir {
            let root = fs::canonicalize(dir).map_err(|error| {
                ConfigError::Invalid(format!(
                    "static directory {} is not accessible: {error}",
                    dir.display()
                ))
            })?;
            if !root.is_dir() {
                return Err(ConfigError::Invalid(format!(
                    "static directory {} is not a directory",
                    dir.display()
                )));
            }
            let index = fs::canonicalize(root.join("index.html")).map_err(|error| {
                ConfigError::Invalid(format!(
                    "static directory {} must contain index.html: {error}",
                    dir.display()
                ))
            })?;
            if !index.is_file() || !index.starts_with(&root) {
                return Err(ConfigError::Invalid(format!(
                    "static directory {} index.html must be a file inside the static directory",
                    dir.display()
                )));
            }
        }
        Ok(())
    }
}

fn normalize_log_level(value: &str) -> Result<String, ConfigError> {
    let normalized = value.trim().to_ascii_lowercase();
    if matches!(
        normalized.as_str(),
        "trace" | "debug" | "info" | "warn" | "error"
    ) {
        Ok(normalized)
    } else {
        Err(ConfigError::Invalid(format!(
            "invalid log_level {value:?}; expected trace, debug, info, warn or error"
        )))
    }
}

fn normalize_origin(value: &str) -> Result<String, ConfigError> {
    if value.contains('*') {
        return Err(ConfigError::Invalid(format!(
            "CORS origin {value:?} must not contain a wildcard"
        )));
    }
    let parsed = Url::parse(value)
        .map_err(|error| ConfigError::Invalid(format!("invalid CORS origin {value:?}: {error}")))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(ConfigError::Invalid(format!(
            "CORS origin {value:?} must use http or https"
        )));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(ConfigError::Invalid(format!(
            "CORS origin {value:?} must not contain credentials"
        )));
    }
    if parsed.query().is_some() || parsed.fragment().is_some() || parsed.path() != "/" {
        return Err(ConfigError::Invalid(format!(
            "CORS origin {value:?} must be a bare origin"
        )));
    }
    let origin = parsed.origin().ascii_serialization();
    if origin == "null" {
        return Err(ConfigError::Invalid(format!(
            "invalid CORS origin {value:?}"
        )));
    }
    Ok(origin)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, default)]
pub struct Limits {
    pub max_rooms: u64,
    pub max_file_size_bytes: u64,
    pub max_room_storage_bytes: u64,
    pub max_total_storage_bytes: u64,
    pub max_entries_per_room: u64,
    pub max_text_bytes: u64,
    pub max_label_chars: u64,
    pub max_filename_chars: u64,
    pub max_concurrent_uploads: u64,
    pub max_concurrent_uploads_per_room: u64,
    pub create_rooms_per_hour_per_ip: u64,
    pub guess_failures_per_minute_per_ip: u64,
    pub guess_cooldown_seconds: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_rooms: 20,
            max_file_size_bytes: 256 * 1024 * 1024,
            max_room_storage_bytes: 1024 * 1024 * 1024,
            max_total_storage_bytes: 20 * 1024 * 1024 * 1024,
            max_entries_per_room: 500,
            max_text_bytes: 16 * 1024,
            max_label_chars: 32,
            max_filename_chars: 255,
            max_concurrent_uploads: 4,
            max_concurrent_uploads_per_room: 2,
            create_rooms_per_hour_per_ip: 3,
            guess_failures_per_minute_per_ip: 5,
            guess_cooldown_seconds: 60,
        }
    }
}

impl Limits {
    pub fn validate(&self) -> Result<(), ConfigError> {
        for (key, value) in self.values() {
            if value == 0 {
                return Err(ConfigError::Invalid(format!(
                    "limit {key} must be greater than zero"
                )));
            }
        }
        Ok(())
    }

    pub fn set_limit(&mut self, key: &str, value: u64) -> Result<(), ConfigError> {
        if value == 0 {
            return Err(ConfigError::InvalidLimit(format!(
                "value for {key} must be greater than zero"
            )));
        }
        let slot = match key {
            "max_rooms" => &mut self.max_rooms,
            "max_file_size_bytes" => &mut self.max_file_size_bytes,
            "max_room_storage_bytes" => &mut self.max_room_storage_bytes,
            "max_total_storage_bytes" => &mut self.max_total_storage_bytes,
            "max_entries_per_room" => &mut self.max_entries_per_room,
            "max_text_bytes" => &mut self.max_text_bytes,
            "max_label_chars" => &mut self.max_label_chars,
            "max_filename_chars" => &mut self.max_filename_chars,
            "max_concurrent_uploads" => &mut self.max_concurrent_uploads,
            "max_concurrent_uploads_per_room" => &mut self.max_concurrent_uploads_per_room,
            "create_rooms_per_hour_per_ip" => &mut self.create_rooms_per_hour_per_ip,
            "guess_failures_per_minute_per_ip" => &mut self.guess_failures_per_minute_per_ip,
            "guess_cooldown_seconds" => &mut self.guess_cooldown_seconds,
            _ => {
                return Err(ConfigError::InvalidLimit(format!(
                    "unknown limit key {key:?}"
                )));
            }
        };
        *slot = value;
        Ok(())
    }

    /// Return every limit key/value pair in a stable order.
    pub fn values(&self) -> [(&'static str, u64); 13] {
        [
            ("max_rooms", self.max_rooms),
            ("max_file_size_bytes", self.max_file_size_bytes),
            ("max_room_storage_bytes", self.max_room_storage_bytes),
            ("max_total_storage_bytes", self.max_total_storage_bytes),
            ("max_entries_per_room", self.max_entries_per_room),
            ("max_text_bytes", self.max_text_bytes),
            ("max_label_chars", self.max_label_chars),
            ("max_filename_chars", self.max_filename_chars),
            ("max_concurrent_uploads", self.max_concurrent_uploads),
            (
                "max_concurrent_uploads_per_room",
                self.max_concurrent_uploads_per_room,
            ),
            (
                "create_rooms_per_hour_per_ip",
                self.create_rooms_per_hour_per_ip,
            ),
            (
                "guess_failures_per_minute_per_ip",
                self.guess_failures_per_minute_per_ip,
            ),
            ("guess_cooldown_seconds", self.guess_cooldown_seconds),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINIMAL: &str = r#"
listen = "192.0.2.10:8080"
data_dir = "/tmp/roomcrate-data"
admin_socket = "/tmp/roomcrate-admin.sock"
"#;

    #[test]
    fn minimal_config_uses_defaults() {
        let config = Config::from_toml_str(MINIMAL).expect("config");
        assert_eq!(config.listen.port(), 8080);
        assert_eq!(config.limits, Limits::default());
        assert!(config.cors_origins.is_empty());
        assert!(config.trusted_proxies.is_empty());
    }

    #[test]
    fn unknown_top_level_key_is_rejected() {
        let error = Config::from_toml_str(&format!("{MINIMAL}\nextra = true\n"))
            .expect_err("unknown key must fail");
        assert!(error.to_string().contains("unknown field"));
    }

    #[test]
    fn missing_required_field_is_rejected() {
        let text = r#"
listen = "192.0.2.10:8080"
data_dir = "/tmp/roomcrate-data"
"#;
        assert!(Config::from_toml_str(text).is_err());
    }

    #[test]
    fn zero_limit_is_rejected() {
        let error = Config::from_toml_str(&format!("{MINIMAL}\n[limits]\nmax_rooms = 0\n"))
            .expect_err("zero limit must fail");
        assert!(error.to_string().contains("greater than zero"));
    }

    #[test]
    fn unknown_limit_key_is_rejected() {
        let error = Config::from_toml_str(&format!("{MINIMAL}\n[limits]\nmax_unknown = 1\n"))
            .expect_err("unknown limit must fail");
        assert!(error.to_string().contains("unknown field"));
    }

    #[test]
    fn cors_origins_are_normalized_and_validated() {
        let text = format!(
            "{MINIMAL}\ncors_origins = [\"HTTP://Example.COM:80/\", \"https://app.example.com:5173\"]\n"
        );
        let config = Config::from_toml_str(&text).expect("config");
        assert_eq!(
            config.cors_origins,
            vec!["http://example.com", "https://app.example.com:5173"]
        );

        for bad in [
            "*",
            "http://example.com/path",
            "ftp://example.com",
            "http://user@example.com",
        ] {
            let text = format!("{MINIMAL}\ncors_origins = [\"{bad}\"]\n");
            assert!(Config::from_toml_str(&text).is_err(), "origin {bad:?}");
        }
    }

    #[test]
    fn trusted_proxies_are_parsed() {
        let text = format!("{MINIMAL}\ntrusted_proxies = [\"127.0.0.1/32\", \"fd00::/8\"]\n");
        let config = Config::from_toml_str(&text).expect("config");
        assert_eq!(config.trusted_proxies.len(), 2);
        assert!(
            Config::from_toml_str(&format!("{MINIMAL}\ntrusted_proxies = [\"not-a-cidr\"]\n"))
                .is_err()
        );
    }

    #[test]
    fn set_limit_validates_key_and_value() {
        let mut limits = Limits::default();
        limits.set_limit("max_rooms", 30).expect("set");
        assert_eq!(limits.max_rooms, 30);
        assert!(limits.set_limit("max_rooms", 0).is_err());
        assert!(limits.set_limit("no_such_key", 1).is_err());
    }

    #[test]
    fn static_dir_validation_requires_index() {
        let dir = tempfile::tempdir().expect("tempdir");
        let text = format!(
            "{MINIMAL}\nstatic_dir = {:?}\n",
            dir.path().display().to_string()
        );
        let config = Config::from_toml_str(&text).expect("config");
        assert!(config.validate_serve_paths().is_err());
        fs::write(dir.path().join("index.html"), "ok").expect("index");
        config.validate_serve_paths().expect("valid static dir");
    }

    #[test]
    fn static_index_symlink_escape_is_rejected() {
        let dir = tempfile::tempdir().expect("tempdir");
        let web = dir.path().join("web");
        fs::create_dir(&web).expect("web dir");
        let outside = dir.path().join("outside.html");
        fs::write(&outside, "outside").expect("outside index");
        std::os::unix::fs::symlink(&outside, web.join("index.html")).expect("symlink index");
        let text = format!("{MINIMAL}\nstatic_dir = {:?}\n", web.display().to_string());
        let config = Config::from_toml_str(&text).expect("config");
        let error = config
            .validate_serve_paths()
            .expect_err("escaping index must fail");
        assert!(error.to_string().contains("inside the static directory"));
    }
}
