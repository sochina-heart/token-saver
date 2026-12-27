mod compact;
mod config;
mod gain;
mod proxy;
mod recall;
mod telemetry;

use axum::extract::{Request, State};
use axum::http::header::CONTENT_TYPE;
use axum::response::{IntoResponse, Response};
use axum::routing::any;
use axum::Router;
use std::process::exit;
use std::sync::Arc;

use crate::proxy::Proxy;
use crate::telemetry::Logger;

const VERSION: &str = {
    const RAW: &str = include_str!("../VERSION");
    RAW.trim_ascii()
};
const COMMIT: &str = match option_env!("TOKEN_SAVER_COMMIT") {
    Some(v) => v,
    None => "none",
};
const BUILD_DATE: &str = match option_env!("TOKEN_SAVER_BUILD_DATE") {
    Some(v) => v,
    None => "unknown",
};

const USAGE: &str = "local compaction proxy for AI coding agents

Usage:
  {name} [flags]              run the proxy in the foreground
  {name} env [flags]          print shell exports for agent base URLs
  {name} gain [flags]         show token savings summary and history
  {name} recall <id>         print original output saved for a recall id
  {name} recall --purge --yes  delete all archived recall outputs
  {name} --version            print version

Examples:
  {name} --port 8081
  {name} --codex-auth --port 8081
  eval \"$({name} env --port 8081)\"
  {name} gain

Short alias: tks

Flags:
";

#[derive(Clone)]
struct AppState {
    proxy: Arc<Proxy>,
    upstream: String,
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(|s| s.as_str()) == Some("env") {
        exit(run_env(&args[1..]));
    }
    if args.first().map(|s| s.as_str()) == Some("gain") {
        exit(gain::run(&args[1..]));
    }
    if args.first().map(|s| s.as_str()) == Some("recall") {
        exit(recall::run(&args[1..]));
    }

    let mut config_path: Option<String> = None;
    let mut port: Option<i64> = None;
    let mut upstream: Option<String> = None;
    let mut verbose: Option<bool> = None;
    let mut dump_dir: Option<String> = None;
    let mut codex_auth: Option<bool> = None;
    let mut level: Option<i64> = None;
    let mut show_version = false;

    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--" {
            break;
        }
        if !arg.starts_with('-') {
            break;
        }
        let flag = arg.trim_start_matches('-');
        let (name, inline_val) = match flag.split_once('=') {
            Some((n, v)) => (n, Some(v.to_string())),
            None => (flag, None),
        };
        match name {
            "config" => {
                let v = match take_value(&args, &mut i, inline_val) {
                    Ok(v) => v,
                    Err(e) => {
                        eprintln!("token-saver: {}", e);
                        print_usage();
                        exit(2);
                    }
                };
                config_path = Some(v);
            }
            "port" => {
                let v = match take_value(&args, &mut i, inline_val) {
                    Ok(v) => v,
                    Err(e) => {
                        eprintln!("token-saver: {}", e);
                        print_usage();
                        exit(2);
                    }
                };
                match v.parse::<i64>() {
                    Ok(p) => port = Some(p),
                    Err(_) => {
                        eprintln!(
                            "token-saver: invalid value {:?} for flag -port: parse error",
                            v
                        );
                        print_usage();
                        exit(2);
                    }
                }
            }
            "upstream" => {
                let v = match take_value(&args, &mut i, inline_val) {
                    Ok(v) => v,
                    Err(e) => {
                        eprintln!("token-saver: {}", e);
                        print_usage();
                        exit(2);
                    }
                };
                upstream = Some(v);
            }
            "verbose" => {
                let v = match bool_value(inline_val) {
                    Ok(v) => v,
                    Err(e) => {
                        eprintln!("token-saver: {}", e);
                        print_usage();
                        exit(2);
                    }
                };
                verbose = Some(v);
            }
            "level" => {
                let v = match take_value(&args, &mut i, inline_val) {
                    Ok(v) => v,
                    Err(e) => {
                        eprintln!("token-saver: {}", e);
                        print_usage();
                        exit(2);
                    }
                };
                match v.parse::<i64>() {
                    Ok(n) => level = Some(n),
                    Err(_) => {
                        eprintln!(
                            "token-saver: invalid value {:?} for flag -level: parse error",
                            v
                        );
                        print_usage();
                        exit(2);
                    }
                }
            }
            "dump-compacted" => {
                let v = match take_value(&args, &mut i, inline_val) {
                    Ok(v) => v,
                    Err(e) => {
                        eprintln!("token-saver: {}", e);
                        print_usage();
                        exit(2);
                    }
                };
                dump_dir = Some(v);
            }
            "codex-auth" => {
                let v = match bool_value(inline_val) {
                    Ok(v) => v,
                    Err(e) => {
                        eprintln!("token-saver: {}", e);
                        print_usage();
                        exit(2);
                    }
                };
                codex_auth = Some(v);
            }
            "version" => {
                show_version = match bool_value(inline_val) {
                    Ok(v) => v,
                    Err(e) => {
                        eprintln!("token-saver: {}", e);
                        print_usage();
                        exit(2);
                    }
                };
            }
            "help" | "h" => {
                print_usage();
                exit(0);
            }
            _ => {
                eprintln!("token-saver: flag provided but not defined: -{}", name);
                print_usage();
                exit(2);
            }
        }
        i += 1;
    }

    if show_version {
        println!(
            "token-saver {} (commit {}, built {})",
            VERSION, COMMIT, BUILD_DATE
        );
        return;
    }

    let cfg_path = config_path.unwrap_or_else(config::default_path);
    let mut cfg = match config::load(&cfg_path) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("token-saver: failed to load config {}: {}", cfg_path, e);
            exit(1);
        }
    };

    if let Some(p) = port {
        cfg.port = p;
    }
    if let Some(u) = upstream {
        cfg.upstream = u;
    }
    if let Some(v) = verbose {
        cfg.verbose = v;
    }
    if let Some(d) = dump_dir {
        cfg.dump_dir = d;
    }
    if let Some(v) = codex_auth {
        cfg.codex_auth = v;
    }
    if let Some(n) = level {
        cfg.level = n;
    }
    let compression_level = match compact::CompressionLevel::parse_i64(cfg.level) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("token-saver: {}", e);
            exit(2);
        }
    };

    let logger = Arc::new(Logger::new());
    let registry = Arc::new(compact::Registry::default_registry().with_level(compression_level));
    let proxy = Arc::new(Proxy::new(proxy::Config {
        upstream: cfg.upstream.clone(),
        verbose: cfg.verbose,
        logger: logger.clone(),
        registry,
        dump_dir: cfg.dump_dir.clone(),
        codex_auth: cfg.codex_auth,
    }));

    let state = AppState {
        proxy,
        upstream: cfg.upstream.clone(),
    };

    let app = Router::new()
        .route("/health", any(health))
        .fallback(proxy_handler)
        .with_state(state);

    let addr = format!("127.0.0.1:{}", cfg.port);
    let listener = match tokio::net::TcpListener::bind(&addr).await {
        Ok(l) => l,
        Err(e) => {
            eprintln!("token-saver: listen {}: {}", addr, e);
            exit(1);
        }
    };
    let bound_addr = match listener.local_addr() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("token-saver: listen {}: {}", addr, e);
            exit(1);
        }
    };

    eprintln!("token-saver listening on {}", bound_addr);
    if cfg.upstream.is_empty() {
        eprintln!("  upstream: autodetect (/v1/messages → Anthropic; OpenAI paths → OpenAI or Codex subscription)");
    } else {
        eprintln!("  upstream: {}", cfg.upstream);
    }
    eprintln!("  level: {}", compression_level.get());
    if !cfg.dump_dir.is_empty() {
        eprintln!("  dump-compacted: {}", cfg.dump_dir);
    }

    if let Err(e) = axum::serve(listener, app).await {
        eprintln!("token-saver: {}", e);
        exit(1);
    }
}

async fn health(State(st): State<AppState>) -> Response {
    let version = serde_json::to_string(VERSION).unwrap_or_else(|_| "\"dev\"".to_string());
    let upstream = serde_json::to_string(&st.upstream).unwrap_or_else(|_| "\"\"".to_string());
    let body = format!(
        "{{\"status\":\"ok\",\"service\":\"token-saver\",\"version\":{},\"upstream\":{},\"level\":{}}}",
        version,
        upstream,
        st.proxy.cfg.registry.level().get()
    );
    ([(CONTENT_TYPE, "application/json")], body).into_response()
}

async fn proxy_handler(State(st): State<AppState>, req: Request) -> Response {
    st.proxy.handle_request(req).await
}

fn take_value(args: &[String], i: &mut usize, inline: Option<String>) -> Result<String, String> {
    if let Some(v) = inline {
        return Ok(v);
    }
    if *i + 1 >= args.len() {
        return Err("flag needs an argument".to_string());
    }
    *i += 1;
    Ok(args[*i].clone())
}

fn bool_value(inline: Option<String>) -> Result<bool, String> {
    match inline {
        None => Ok(true),
        Some(v) => match v.as_str() {
            "true" | "1" | "t" | "T" | "TRUE" | "True" => Ok(true),
            "false" | "0" | "f" | "F" | "FALSE" | "False" => Ok(false),
            _ => Err(format!("invalid boolean value {:?}", v)),
        },
    }
}

fn run_env(args: &[String]) -> i32 {
    let mut config_path: Option<String> = None;
    let mut host = "127.0.0.1".to_string();
    let mut port: Option<i64> = None;

    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--" {
            if i + 1 < args.len() {
                env_usage();
                return 2;
            }
            break;
        }
        if !arg.starts_with('-') {
            env_usage();
            return 2;
        }
        let flag = arg.trim_start_matches('-');
        let (name, inline_val) = match flag.split_once('=') {
            Some((n, v)) => (n, Some(v.to_string())),
            None => (flag, None),
        };
        match name {
            "config" => {
                let v = match take_value(args, &mut i, inline_val) {
                    Ok(v) => v,
                    Err(e) => {
                        eprintln!("token-saver: {}", e);
                        env_usage();
                        return 2;
                    }
                };
                config_path = Some(v);
            }
            "host" => {
                let v = match take_value(args, &mut i, inline_val) {
                    Ok(v) => v,
                    Err(e) => {
                        eprintln!("token-saver: {}", e);
                        env_usage();
                        return 2;
                    }
                };
                if !is_valid_host(&v) {
                    eprintln!("token-saver: invalid host {:?}", v);
                    env_usage();
                    return 2;
                }
                host = v;
            }
            "port" => {
                let v = match take_value(args, &mut i, inline_val) {
                    Ok(v) => v,
                    Err(e) => {
                        eprintln!("token-saver: {}", e);
                        env_usage();
                        return 2;
                    }
                };
                match v.parse::<i64>() {
                    Ok(p) => port = Some(p),
                    Err(_) => {
                        eprintln!("token-saver: invalid value {:?} for flag -port", v);
                        env_usage();
                        return 2;
                    }
                }
            }
            "help" | "h" => {
                env_usage();
                return 0;
            }
            _ => {
                eprintln!("token-saver: flag provided but not defined: -{}", name);
                env_usage();
                return 2;
            }
        }
        i += 1;
    }

    let cfg_path = config_path.unwrap_or_else(config::default_path);
    let mut cfg = match config::load(&cfg_path) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("token-saver: failed to load config {}: {}", cfg_path, e);
            return 1;
        }
    };
    if let Some(p) = port {
        cfg.port = p;
    }

    print!("{}", env_exports(&host, cfg.port));
    0
}

fn env_usage() {
    eprintln!(
        "Usage: {} env [--host HOST] [--port PORT] [--config PATH]",
        invoked_name()
    );
    eprintln!("  -config string");
    eprintln!("        path to JSON config file");
    eprintln!("  -host string");
    eprintln!("        host used in exported base URLs (default \"127.0.0.1\")");
    eprintln!("  -port int");
    eprintln!("        proxy port used in exported base URLs (overrides config; default 8081)");
}

pub fn env_exports(host: &str, port: i64) -> String {
    let host_fmt = if host.contains(':') && !(host.starts_with('[') && host.ends_with(']')) {
        format!("[{}]", host)
    } else {
        host.to_string()
    };
    let base = format!("http://{}:{}", host_fmt, port);
    format!(
        "export ANTHROPIC_BASE_URL={}\nexport OPENAI_BASE_URL={}/v1\n",
        shell_quote(&base),
        shell_quote(&base)
    )
}

fn shell_quote(value: &str) -> String {
    if value.bytes().all(|b| {
        b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b':' | b'/' | b'[' | b']')
    }) {
        value.to_string()
    } else {
        format!("'{}'", value.replace('\'', "'\\''"))
    }
}

fn is_valid_host(host: &str) -> bool {
    let raw = if host.starts_with('[') && host.ends_with(']') {
        &host[1..host.len() - 1]
    } else {
        host
    };
    if raw.parse::<std::net::Ipv4Addr>().is_ok() || raw.parse::<std::net::Ipv6Addr>().is_ok() {
        return true;
    }
    if host.starts_with('[') || host.ends_with(']') || raw.is_empty() || raw.len() > 253 {
        return false;
    }
    let name = raw.strip_suffix('.').unwrap_or(raw);
    !name.is_empty()
        && name.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

pub fn invoked_name() -> String {
    let raw = std::env::args()
        .next()
        .unwrap_or_else(|| "token-saver".to_string());
    let stem = std::path::Path::new(&raw)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("token-saver");
    if stem.eq_ignore_ascii_case("tks") {
        "tks".to_string()
    } else {
        "token-saver".to_string()
    }
}

fn print_usage() {
    eprint!("{}", USAGE.replace("{name}", &invoked_name()));
    eprintln!("  -codex-auth");
    eprintln!("        enable Codex subscription auth injection from auth.json (default false)");
    eprintln!("  -config string");
    eprintln!("        path to JSON config file");
    eprintln!("  -dump-compacted string");
    eprintln!("        directory to dump raw + compacted tool outputs (debug; empty disables)");
    eprintln!("  -level int");
    eprintln!("        compression level 0..=4 (overrides config; default 2; higher keeps less)");
    eprintln!("  -port int");
    eprintln!("        proxy listen port (overrides config; default 8081)");
    eprintln!("  -upstream string");
    eprintln!("        upstream API URL (overrides config)");
    eprintln!("  -verbose");
    eprintln!("        verbose logging (overrides config)");
    eprintln!("  -version");
    eprintln!("        print version and exit");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_exports_ipv4() {
        let got = env_exports("127.0.0.1", 8081);
        let want = "export ANTHROPIC_BASE_URL=http://127.0.0.1:8081\nexport OPENAI_BASE_URL=http://127.0.0.1:8081/v1\n";
        assert_eq!(got, want);
    }

    #[test]
    fn env_exports_ipv6() {
        let got = env_exports("::1", 8081);
        assert!(got.contains("http://[::1]:8081"), "got: {}", got);
    }

    #[test]
    fn env_exports_quotes_unsafe_host() {
        let got = env_exports("127.0.0.1; touch /tmp/x", 8081);
        assert!(
            got.contains("ANTHROPIC_BASE_URL='http://127.0.0.1; touch /tmp/x:8081'"),
            "got: {}",
            got
        );
    }

    #[test]
    fn env_host_validation() {
        assert!(is_valid_host("127.0.0.1"));
        assert!(is_valid_host("::1"));
        assert!(is_valid_host("[::1]"));
        assert!(is_valid_host("localhost"));
        assert!(is_valid_host("proxy.example.com"));
        assert!(!is_valid_host("127.0.0.1; rm -rf /"));
        assert!(!is_valid_host("$(id)"));
        assert!(!is_valid_host("bad host"));
        assert!(!is_valid_host(""));
    }
}
