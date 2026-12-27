use serde::Deserialize;
use std::path::PathBuf;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Config {
    pub upstream: String,
    pub port: i64,
    pub verbose: bool,
    pub dump_dir: String,
    pub level: i64,
    pub codex_auth: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            upstream: String::new(),
            port: 8081,
            verbose: false,
            dump_dir: String::new(),
            level: crate::compact::level::DEFAULT_LEVEL as i64,
            codex_auth: false,
        }
    }
}

pub fn default_path() -> String {
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
        if !xdg.is_empty() {
            return PathBuf::from(xdg)
                .join("token-saver")
                .join("config.json")
                .to_string_lossy()
                .into_owned();
        }
    }
    match std::env::var_os("HOME") {
        Some(home) if !home.is_empty() => PathBuf::from(home)
            .join(".config")
            .join("token-saver")
            .join("config.json")
            .to_string_lossy()
            .into_owned(),
        _ => String::new(),
    }
}

/// Load reads config from path, merged on top of defaults. A missing file is not
/// an error — defaults are returned.
pub fn load(path: &str) -> Result<Config, String> {
    let mut cfg = Config::default();
    if path.is_empty() {
        return Ok(cfg);
    }
    let data = match std::fs::read(path) {
        Ok(d) => d,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(cfg),
        Err(e) => return Err(e.to_string()),
    };
    cfg = serde_json::from_slice(&data).map_err(|e| e.to_string())?;
    crate::compact::CompressionLevel::parse_i64(cfg.level)?;
    Ok(cfg)
}
