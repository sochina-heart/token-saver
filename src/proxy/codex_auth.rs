use serde::Deserialize;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

#[derive(Debug, Clone)]
pub struct CodexAuth {
    pub access_token: String,
    pub account_id: String,
}

#[derive(Default)]
struct State {
    cached: Option<Arc<CodexAuth>>,
    mod_time: Option<SystemTime>,
    warned_missing: bool,
    warned_parse: bool,
}

pub struct CodexAuthSource {
    pub(crate) path: PathBuf,
    state: Mutex<State>,
}

impl CodexAuthSource {
    pub fn new() -> Option<Self> {
        let p = codex_auth_path();
        if p.is_empty() {
            return None;
        }
        Some(Self {
            path: PathBuf::from(p),
            state: Mutex::new(State::default()),
        })
    }

    #[allow(dead_code)]
    pub(crate) fn with_path(path: PathBuf) -> Self {
        Self {
            path,
            state: Mutex::new(State::default()),
        }
    }

    pub fn load(&self) -> Option<Arc<CodexAuth>> {
        let mut st = self.state.lock().unwrap_or_else(|p| p.into_inner());

        let info = match std::fs::metadata(&self.path) {
            Ok(i) => i,
            Err(e) => {
                if !st.warned_missing {
                    eprintln!("token-saver: codex auth.json not available at {} ({}) — subscription auth bridge disabled", self.path.display(), e);
                    st.warned_missing = true;
                }
                st.cached = None;
                return None;
            }
        };
        st.warned_missing = false;
        let mtime = info.modified().ok();

        if st.cached.is_some() && mtime.is_some() && st.mod_time == mtime {
            return st.cached.clone();
        }

        let data = match std::fs::read(&self.path) {
            Ok(d) => d,
            Err(e) => {
                if !st.warned_parse {
                    eprintln!("token-saver: failed to read codex auth.json: {}", e);
                    st.warned_parse = true;
                }
                return st.cached.clone();
            }
        };

        #[derive(Deserialize)]
        struct Tokens {
            #[serde(default)]
            access_token: String,
            #[serde(default)]
            account_id: String,
        }
        #[derive(Deserialize)]
        struct Parsed {
            tokens: Option<Tokens>,
        }

        let parsed: Parsed = match serde_json::from_slice(&data) {
            Ok(p) => p,
            Err(e) => {
                if !st.warned_parse {
                    eprintln!("token-saver: failed to parse codex auth.json: {}", e);
                    st.warned_parse = true;
                }
                return st.cached.clone();
            }
        };
        st.warned_parse = false;

        match parsed.tokens {
            None => {
                st.cached = None;
                st.mod_time = mtime;
                None
            }
            Some(t) if t.access_token.is_empty() => {
                st.cached = None;
                st.mod_time = mtime;
                None
            }
            Some(t) => {
                let auth = Arc::new(CodexAuth {
                    access_token: t.access_token,
                    account_id: t.account_id,
                });
                st.cached = Some(auth.clone());
                st.mod_time = mtime;
                Some(auth)
            }
        }
    }
}

/// codexAuthPath resolves $CODEX_HOME/auth.json (or ~/.codex/auth.json).
pub fn codex_auth_path() -> String {
    if let Some(h) = std::env::var_os("CODEX_HOME") {
        if !h.is_empty() {
            return PathBuf::from(h)
                .join("auth.json")
                .to_string_lossy()
                .into_owned();
        }
    }
    match std::env::var_os("HOME") {
        Some(home) if !home.is_empty() => PathBuf::from(home)
            .join(".codex")
            .join("auth.json")
            .to_string_lossy()
            .into_owned(),
        _ => String::new(),
    }
}

pub fn is_codex_subscription_upstream(upstream: &str) -> bool {
    let u = upstream.to_lowercase();
    let u = u.trim_end_matches('/');
    u == "https://codex.openai.com" || u.starts_with("https://codex.openai.com/")
}
