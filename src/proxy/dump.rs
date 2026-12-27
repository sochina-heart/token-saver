use chrono::Utc;
use serde_json::json;
use std::io::Write;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use super::proxy::{tool_use_summary, Proxy, ToolUse};

pub fn dump_artifact(
    p: &Proxy,
    call_id: &str,
    tu: &ToolUse,
    raw: &str,
    final_out: &str,
    compactor: &str,
) {
    if p.cfg.dump_dir.is_empty() {
        return;
    }
    if let Err(e) = ensure_private_dir(Path::new(&p.cfg.dump_dir)) {
        if p.cfg.verbose {
            eprintln!("dump: mkdir {}: {}", p.cfg.dump_dir, e);
        }
        return;
    }

    let base = dump_basename(call_id, &tu.name);
    let orig_path = Path::new(&p.cfg.dump_dir).join(format!("{}.orig.txt", base));
    let comp_path = Path::new(&p.cfg.dump_dir).join(format!("{}.comp.txt", base));
    let meta_path = Path::new(&p.cfg.dump_dir).join(format!("{}.meta.json", base));

    write_dump(&orig_path, raw.as_bytes(), p.cfg.verbose);
    write_dump(&comp_path, final_out.as_bytes(), p.cfg.verbose);

    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let meta = json!({
        "ts": ts,
        "call_id": call_id,
        "tool_name": tu.name,
        "input_summary": tool_use_summary(tu),
        "compactor": compactor,
        "level": p.cfg.registry.level().get(),
        "original_chars": raw.len(),
        "compacted_chars": final_out.len(),
        "changed": raw != final_out,
    });
    if let Ok(b) = serde_json::to_vec_pretty(&meta) {
        write_dump(&meta_path, &b, p.cfg.verbose);
    }
}

fn dump_basename(call_id: &str, tool_name: &str) -> String {
    let ts = Utc::now()
        .format("%Y%m%dT%H%M%S%.3f")
        .to_string()
        .replace('.', "-");
    let mut safe_name = sanitize_segment(tool_name);
    if safe_name.is_empty() {
        safe_name = "tool".to_string();
    }
    let short_id = short_call_id(call_id);
    format!("{}-{}-{}", ts, safe_name, short_id)
}

fn sanitize_segment(s: &str) -> String {
    let mut b = String::with_capacity(s.len());
    for &c in s.as_bytes() {
        if c.is_ascii_lowercase()
            || c.is_ascii_uppercase()
            || c.is_ascii_digit()
            || c == b'_'
            || c == b'-'
        {
            b.push(c as char);
        } else {
            b.push('_');
        }
    }
    b
}

fn short_call_id(id: &str) -> String {
    let s = sanitize_segment(id);
    let max_len = 16;
    if s.len() > max_len {
        return s[..max_len].to_string();
    }
    if s.is_empty() {
        return "noid".to_string();
    }
    s
}

fn ensure_private_dir(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true).mode(0o700);
        if let Err(e) = builder.create(dir) {
            if e.kind() != std::io::ErrorKind::AlreadyExists {
                return Err(e);
            }
        }
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    #[cfg(not(unix))]
    std::fs::create_dir_all(dir)?;
    Ok(())
}

fn write_dump(path: &Path, data: &[u8], verbose: bool) {
    let result = (|| -> std::io::Result<()> {
        let mut options = std::fs::OpenOptions::new();
        options.create(true).write(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = file.set_permissions(std::fs::Permissions::from_mode(0o600));
        }
        file.write_all(data)
    })();
    if let Err(e) = result {
        if verbose {
            eprintln!("dump: write {}: {}", path.display(), e);
        }
    }
}
