use chrono::{Datelike, Local, TimeZone};
use serde::Serialize;
use std::collections::BTreeMap;
use std::io::{self, IsTerminal, Write};
use std::path::Path;
use std::thread;
use std::time::Duration;

use crate::compact::match_cmd::{invocation_argv, program_name, strip_cd_prefixes};
use crate::telemetry::{self, Entry, ToolResult};

macro_rules! outln {
    () => {
        outln!("")
    };
    ($($arg:tt)*) => {{
        use std::io::Write;
        if writeln!(std::io::stdout(), $($arg)*).is_err() {
            std::process::exit(0);
        }
    }};
}

const TOP_COMMANDS: usize = 10;
const HISTORY_LIMIT: usize = 10;
const GRAPH_DAYS: i64 = 30;

#[derive(Clone, Debug)]
struct GainArgs {
    project: bool,
    graph: bool,
    history: bool,
    quota: bool,
    tier: String,
    daily: bool,
    weekly: bool,
    monthly: bool,
    all: bool,
    format: String,
    failures: bool,
    reset: bool,
    yes: bool,
    watch: bool,
    text: bool,
    by_method: bool,
    by_rule: bool,
    by_layer: bool,
    all_commands: bool,
}

impl Default for GainArgs {
    fn default() -> Self {
        Self {
            project: false,
            graph: false,
            history: false,
            quota: false,
            tier: "20x".to_string(),
            daily: false,
            weekly: false,
            monthly: false,
            all: false,
            format: "text".to_string(),
            failures: false,
            reset: false,
            yes: false,
            watch: false,
            text: false,
            by_method: false,
            by_rule: false,
            by_layer: false,
            all_commands: false,
        }
    }
}

#[derive(Clone, Debug)]
struct Sample {
    ts: i64,
    command: String,
    tool_name: String,
    compactor: String,
    original_chars: usize,
    compacted_chars: usize,
    prompt_tokens: usize,
    cached_tokens: usize,
    passthrough_reason: String,
}

#[derive(Clone, Debug, Default, Serialize)]
struct Totals {
    commands: usize,
    original_chars: usize,
    compacted_chars: usize,
    input_tokens: usize,
    output_tokens: usize,
    saved_tokens: usize,
    saving_pct: f64,
    prompt_tokens: usize,
    cached_tokens: usize,
}

#[derive(Clone, Debug, Serialize)]
struct GroupRow {
    name: String,
    count: usize,
    saved_tokens: usize,
    saving_pct: f64,
}

#[derive(Clone, Debug, Serialize)]
struct PeriodRow {
    period: String,
    commands: usize,
    original_chars: usize,
    compacted_chars: usize,
    input_tokens: usize,
    output_tokens: usize,
    saved_tokens: usize,
    saving_pct: f64,
}

#[derive(Clone, Debug, Serialize)]
struct HistoryRow {
    ts: i64,
    command: String,
    saved_tokens: usize,
    saving_pct: f64,
}

pub fn run(args: &[String]) -> i32 {
    let parsed = match parse_args(args) {
        Ok(v) => v,
        Err(msg) => {
            eprintln!("{}: {}", crate::invoked_name(), msg);
            print_usage();
            return 2;
        }
    };
    if parsed.help {
        print_usage();
        return 0;
    }
    if let Some(flag) = parsed.unsupported {
        eprintln!(
            "{}: {} is not available; token-saver does not implement RTK CCR, pipeline rules, or shadow rules",
            crate::invoked_name(),
            flag
        );
        return 2;
    }

    if parsed.args.reset {
        return run_reset(parsed.args.yes);
    }

    if parsed.args.watch && !parsed.args.text {
        return run_watch(&parsed.args);
    }

    match render(&parsed.args) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{}: {}", crate::invoked_name(), e);
            1
        }
    }
}

struct Parsed {
    args: GainArgs,
    help: bool,
    unsupported: Option<String>,
}

fn parse_args(args: &[String]) -> Result<Parsed, String> {
    let mut out = GainArgs::default();
    let mut help = false;
    let mut unsupported = None;
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--" {
            break;
        }
        if !arg.starts_with('-') {
            return Err(format!("unexpected argument {:?}", arg));
        }
        let flag = arg.trim_start_matches('-');
        let (name, inline_val) = match flag.split_once('=') {
            Some((n, v)) => (n, Some(v.to_string())),
            None => (flag, None),
        };
        match name {
            "p" | "project" => out.project = true,
            "g" | "graph" => out.graph = true,
            "H" | "history" => out.history = true,
            "q" | "quota" => out.quota = true,
            "t" | "tier" => {
                out.tier = take_value(args, &mut i, inline_val)?;
            }
            "d" | "daily" => out.daily = true,
            "w" | "weekly" => out.weekly = true,
            "m" | "monthly" => out.monthly = true,
            "a" | "all" => out.all = true,
            "f" | "format" => {
                out.format = take_value(args, &mut i, inline_val)?;
            }
            "F" | "failures" => out.failures = true,
            "reset" => out.reset = true,
            "yes" => out.yes = true,
            "watch" => out.watch = true,
            "text" => out.text = true,
            "by-method" => out.by_method = true,
            "by-rule" => out.by_rule = true,
            "by-layer" => out.by_layer = true,
            "all-commands" => out.all_commands = true,
            "recalls" | "by-pipeline" | "pipeline" | "shadow" => {
                unsupported = Some(format!("--{}", name));
                if name == "pipeline" {
                    let _ = take_value(args, &mut i, inline_val);
                }
            }
            "help" | "h" => help = true,
            _ => return Err(format!("flag provided but not defined: -{}", name)),
        }
        i += 1;
    }
    if !matches!(out.format.as_str(), "text" | "json" | "csv") {
        return Err(format!("invalid format {:?}", out.format));
    }
    if !matches!(out.tier.as_str(), "pro" | "5x" | "20x") {
        return Err(format!("invalid tier {:?}", out.tier));
    }
    Ok(Parsed {
        args: out,
        help,
        unsupported,
    })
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

fn print_usage() {
    let name = crate::invoked_name();
    eprintln!("Show token savings summary and history");
    eprintln!();
    eprintln!("Usage: {} gain [OPTIONS]", name);
    eprintln!();
    eprintln!("Options:");
    eprintln!("  -p, --project          Filter statistics to the current project directory");
    eprintln!("  -g, --graph            Show ASCII graph of daily savings");
    eprintln!("  -H, --history          Show recent command history");
    eprintln!("  -q, --quota            Show monthly quota savings estimate");
    eprintln!("  -t, --tier <TIER>      Subscription tier for quota: pro, 5x, 20x [default: 20x]");
    eprintln!("  -d, --daily            Show daily breakdown");
    eprintln!("  -w, --weekly           Show weekly breakdown");
    eprintln!("  -m, --monthly          Show monthly breakdown");
    eprintln!("  -a, --all              Show daily, weekly, and monthly breakdowns");
    eprintln!("  -f, --format <FORMAT>  Output format: text, json, csv [default: text]");
    eprintln!("  -F, --failures         Show passthrough and error-fallback tool results");
    eprintln!("      --by-method        Savings by compactor");
    eprintln!("      --by-rule          Savings by matched compactor rule");
    eprintln!("      --by-layer         Savings by tool name");
    eprintln!("      --all-commands     With --failures, list every grouped command");
    eprintln!("      --reset            Clear recorded savings");
    eprintln!("      --yes              Skip confirmation prompt when resetting");
    eprintln!("      --watch            Refresh the summary until interrupted");
    eprintln!("      --text             Force the static text view");
    eprintln!("  -h, --help             Print help");
}

fn run_reset(yes: bool) -> i32 {
    if !yes {
        if !io::stdin().is_terminal() {
            eprintln!(
                "{}: --reset needs --yes when stdin is not a terminal",
                crate::invoked_name()
            );
            return 2;
        }
        eprint!(
            "This will clear {} and rotated archives. Continue? [y/N] ",
            telemetry::log_path().display()
        );
        let _ = io::stderr().flush();
        let mut line = String::new();
        if io::stdin().read_line(&mut line).is_err() {
            eprintln!("Aborted.");
            return 1;
        }
        let answer = line.trim();
        if answer != "y" && answer != "Y" && answer != "yes" {
            outln!("Aborted.");
            return 0;
        }
    }
    match telemetry::reset_log() {
        Ok(()) => {
            outln!("Savings stats reset.");
            0
        }
        Err(e) => {
            eprintln!("{}: {}", crate::invoked_name(), e);
            1
        }
    }
}

fn run_watch(args: &GainArgs) -> i32 {
    if !io::stdout().is_terminal() {
        eprintln!(
            "{}: --watch needs a terminal; showing the text view instead",
            crate::invoked_name()
        );
        return match render(args) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("{}: {}", crate::invoked_name(), e);
                1
            }
        };
    }
    loop {
        print!("\x1b[2J\x1b[H");
        if let Err(e) = render(args) {
            eprintln!("{}: {}", crate::invoked_name(), e);
            return 1;
        }
        outln!("Refreshing every 2s. Press Ctrl-C to stop.");
        thread::sleep(Duration::from_secs(2));
    }
}

fn render(args: &GainArgs) -> Result<(), String> {
    let loaded = load_samples(args)?;
    if args.failures {
        return render_failures(&loaded.samples, args);
    }
    if args.by_method || args.by_rule || args.by_layer {
        return render_attribution(&loaded.samples, args);
    }
    match args.format.as_str() {
        "json" => render_json(
            &loaded.samples,
            args,
            loaded.extra_prompt,
            loaded.extra_cached,
            &loaded.cache,
        ),
        "csv" => render_csv(&loaded.samples, args),
        _ => render_text(
            &loaded.samples,
            args,
            loaded.extra_prompt,
            loaded.extra_cached,
            &loaded.cache,
        ),
    }
}

struct LoadedGain {
    samples: Vec<Sample>,
    extra_prompt: usize,
    extra_cached: usize,
    cache: CacheStats,
}

#[derive(Clone, Debug, Default)]
struct CacheStats {
    rewritten: usize,
    bypassed: usize,
    below_threshold: usize,
    rewrite_failed: usize,
    frozen: usize,
}

fn load_samples(args: &GainArgs) -> Result<LoadedGain, String> {
    let entries = telemetry::load_entries()?;
    let scope = if args.project {
        Some(current_project()?)
    } else {
        None
    };
    let mut samples = Vec::new();
    let mut extra_prompt = 0usize;
    let mut extra_cached = 0usize;
    let mut cache = CacheStats::default();
    for entry in entries {
        if let Some(scope) = scope.as_deref() {
            if !cwd_in_project(&entry.cwd, scope) {
                continue;
            }
        }
        cache.observe(&entry);
        if entry.tool_results.is_empty() {
            extra_prompt += entry.prompt_tokens as usize;
            extra_cached += entry.cached_tokens as usize;
            continue;
        }
        samples.extend(samples_from_entry(&entry));
    }
    Ok(LoadedGain {
        samples,
        extra_prompt,
        extra_cached,
        cache,
    })
}

impl CacheStats {
    fn observe(&mut self, entry: &Entry) {
        if entry.rewritten {
            self.rewritten += 1;
        }
        if entry.cache_bypassed {
            self.bypassed += 1;
        }
        if entry.below_threshold {
            self.below_threshold += 1;
        }
        if entry.rewrite_failed {
            self.rewrite_failed += 1;
        }
        if entry.history_frozen {
            self.frozen += 1;
        }
    }

    fn any(&self) -> bool {
        self.rewritten > 0
            || self.bypassed > 0
            || self.below_threshold > 0
            || self.rewrite_failed > 0
            || self.frozen > 0
    }
}

fn samples_from_entry(entry: &Entry) -> Vec<Sample> {
    entry
        .tool_results
        .iter()
        .enumerate()
        .map(|(i, tr)| Sample {
            ts: entry.timestamp,
            command: command_key(tr),
            tool_name: tr.tool_name.clone(),
            compactor: if tr.compactor.is_empty() {
                "passthrough".to_string()
            } else {
                tr.compactor.clone()
            },
            original_chars: tr.original_chars,
            compacted_chars: tr.compacted_chars,
            prompt_tokens: if i == 0 {
                entry.prompt_tokens as usize
            } else {
                0
            },
            cached_tokens: if i == 0 {
                entry.cached_tokens as usize
            } else {
                0
            },
            passthrough_reason: passthrough_reason_key(tr),
        })
        .collect()
}

fn passthrough_reason_key(tr: &ToolResult) -> String {
    if tr.passthrough_reason.is_empty() {
        "unspecified".to_string()
    } else {
        tr.passthrough_reason.clone()
    }
}

fn command_key(tr: &ToolResult) -> String {
    if tr.tool_name == "Bash" {
        if let Some(key) = bash_command_key(&tr.input_summary) {
            return key;
        }
        let first = tr.input_summary.lines().next().unwrap_or("").trim();
        if !first.is_empty() {
            return truncate(first, 40);
        }
    }
    if !tr.tool_name.is_empty() {
        return tr.tool_name.clone();
    }
    "unknown".to_string()
}

fn primary_command_key(tr: &ToolResult) -> String {
    if tr.tool_name != "Bash" {
        return command_key(tr);
    }
    let stripped = strip_cd_prefixes(&tr.input_summary);
    if let Some(key) = bash_command_key(&stripped) {
        return key;
    }
    let first_seg = first_shell_segment(&stripped);
    if let Some(key) = bash_command_key(first_seg) {
        return key;
    }
    let first = first_seg.lines().next().unwrap_or("").trim();
    if !first.is_empty() {
        return truncate(first, 40);
    }
    command_key(tr)
}

fn first_shell_segment(cmd: &str) -> &str {
    let chars: Vec<(usize, char)> = cmd.char_indices().collect();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    let mut i = 0;
    while i < chars.len() {
        let (idx, r) = chars[i];
        if escaped {
            escaped = false;
            i += 1;
            continue;
        }
        if r == '\\' && !in_single {
            escaped = true;
            i += 1;
            continue;
        }
        if r == '\'' && !in_double {
            in_single = !in_single;
            i += 1;
            continue;
        }
        if r == '"' && !in_single {
            in_double = !in_double;
            i += 1;
            continue;
        }
        if !in_single && !in_double {
            if r == ';' || r == '\n' {
                return cmd[..idx].trim();
            }
            if (r == '&' || r == '|') && i + 1 < chars.len() && chars[i + 1].1 == r {
                return cmd[..idx].trim();
            }
        }
        i += 1;
    }
    cmd.trim()
}

fn bash_command_key(cmd: &str) -> Option<String> {
    let argv = invocation_argv(cmd)?;
    if argv.is_empty() {
        return None;
    }
    let prog = program_name(&argv[0]);
    if prog.is_empty() {
        return None;
    }
    if let Some(sub) = first_subcommand(&argv[1..]) {
        return Some(format!("{} {}", prog, sub));
    }
    Some(prog)
}

fn first_subcommand(args: &[String]) -> Option<String> {
    let mut skip_next = false;
    for arg in args {
        if skip_next {
            skip_next = false;
            continue;
        }
        if arg.starts_with('-') {
            if !arg.contains('=') && flag_takes_value(arg) {
                skip_next = true;
            }
            continue;
        }
        if !is_subcommand_token(arg) {
            return None;
        }
        return Some(arg.to_string());
    }
    None
}

fn flag_takes_value(flag: &str) -> bool {
    matches!(
        flag,
        "-n" | "--namespace"
            | "-C"
            | "-c"
            | "--context"
            | "--kubeconfig"
            | "--cluster"
            | "--user"
            | "-o"
            | "--output"
            | "--verbosity"
            | "--config"
            | "--directory"
            | "--project"
            | "--manifest-path"
            | "--target-dir"
            | "--allow-insecure-host"
            | "--cache-dir"
            | "--python"
            | "-p"
            | "--prefix"
            | "--filter"
            | "-F"
            | "--cwd"
            | "-f"
            | "--file"
            | "-t"
            | "--tail"
    )
}

fn is_subcommand_token(arg: &str) -> bool {
    !arg.is_empty()
        && arg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn current_project() -> Result<String, String> {
    let cwd =
        std::env::current_dir().map_err(|e| format!("cannot resolve current directory: {}", e))?;
    Ok(canonicalize_lossy(&cwd))
}

fn canonicalize_lossy(path: &Path) -> String {
    path.canonicalize()
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .to_string()
}

fn cwd_in_project(cwd: &str, scope: &str) -> bool {
    if cwd.is_empty() {
        return false;
    }
    let cwd = canonicalize_lossy(Path::new(cwd));
    cwd == scope || cwd.starts_with(&(scope.to_string() + "/"))
}

fn totals(samples: &[Sample]) -> Totals {
    let mut t = Totals {
        commands: samples.len(),
        ..Totals::default()
    };
    for s in samples {
        t.original_chars += s.original_chars;
        t.compacted_chars += s.compacted_chars;
        t.input_tokens += estimate_tokens(s.original_chars);
        t.output_tokens += estimate_tokens(s.compacted_chars);
        t.prompt_tokens += s.prompt_tokens;
        t.cached_tokens += s.cached_tokens;
    }
    t.saved_tokens = t.input_tokens.saturating_sub(t.output_tokens);
    t.saving_pct = pct(
        t.original_chars.saturating_sub(t.compacted_chars),
        t.original_chars,
    );
    t
}

fn group_by<F>(samples: &[Sample], key: F) -> Vec<GroupRow>
where
    F: Fn(&Sample) -> String,
{
    let mut map: BTreeMap<String, (usize, usize, usize)> = BTreeMap::new();
    for s in samples {
        let slot = map.entry(key(s)).or_insert((0, 0, 0));
        slot.0 += 1;
        slot.1 += s.original_chars;
        slot.2 += s.compacted_chars;
    }
    let mut rows: Vec<GroupRow> = map
        .into_iter()
        .map(|(name, (count, orig, comp))| {
            let saved_chars = orig.saturating_sub(comp);
            GroupRow {
                name,
                count,
                saved_tokens: estimate_tokens(orig).saturating_sub(estimate_tokens(comp)),
                saving_pct: pct(saved_chars, orig),
            }
        })
        .collect();
    rows.sort_by(|a, b| {
        b.saved_tokens
            .cmp(&a.saved_tokens)
            .then_with(|| b.count.cmp(&a.count))
            .then_with(|| a.name.cmp(&b.name))
    });
    rows
}

fn period_rows(samples: &[Sample], kind: PeriodKind) -> Vec<PeriodRow> {
    let mut map: BTreeMap<String, Vec<&Sample>> = BTreeMap::new();
    for s in samples {
        map.entry(period_key(s.ts, kind)).or_default().push(s);
    }
    map.into_iter()
        .map(|(period, rows)| {
            let owned: Vec<Sample> = rows.into_iter().cloned().collect();
            let t = totals(&owned);
            PeriodRow {
                period,
                commands: t.commands,
                original_chars: t.original_chars,
                compacted_chars: t.compacted_chars,
                input_tokens: t.input_tokens,
                output_tokens: t.output_tokens,
                saved_tokens: t.saved_tokens,
                saving_pct: t.saving_pct,
            }
        })
        .collect()
}

#[derive(Clone, Copy)]
enum PeriodKind {
    Day,
    Week,
    Month,
}

fn period_key(ts: i64, kind: PeriodKind) -> String {
    let dt = Local
        .timestamp_opt(ts, 0)
        .single()
        .unwrap_or_else(|| Local.timestamp_opt(0, 0).single().unwrap());
    match kind {
        PeriodKind::Day => dt.format("%Y-%m-%d").to_string(),
        PeriodKind::Week => {
            let weekday = dt.weekday().num_days_from_monday() as i64;
            let monday = dt.date_naive() - chrono::Duration::days(weekday);
            monday.format("%Y-%m-%d").to_string()
        }
        PeriodKind::Month => dt.format("%Y-%m").to_string(),
    }
}

fn render_text(
    samples: &[Sample],
    args: &GainArgs,
    extra_prompt: usize,
    extra_cached: usize,
    cache: &CacheStats,
) -> Result<(), String> {
    if samples.is_empty() && extra_prompt == 0 {
        if args.project {
            return print_empty_project();
        }
        outln!("No tracking data yet.");
        outln!(
            "Run Codex through token-saver to start recording savings in {}.",
            telemetry::log_path().display()
        );
        return Ok(());
    }

    if args.daily || args.weekly || args.monthly || args.all {
        if args.all || args.daily {
            print_period_table("Daily Breakdown", &period_rows(samples, PeriodKind::Day));
        }
        if args.all || args.weekly {
            print_period_table("Weekly Breakdown", &period_rows(samples, PeriodKind::Week));
        }
        if args.all || args.monthly {
            print_period_table(
                "Monthly Breakdown",
                &period_rows(samples, PeriodKind::Month),
            );
        }
        return Ok(());
    }

    let mut t = totals(samples);
    t.prompt_tokens += extra_prompt;
    t.cached_tokens += extra_cached;
    let title = if args.project {
        "Token Saver Savings (Project Scope)"
    } else {
        "Token Saver Savings (Global Scope)"
    };
    outln!("{}", title);
    outln!("{}", "═".repeat(60));
    if args.project {
        outln!("Scope: {}", current_project()?);
    }
    outln!();
    print_kpi("Total commands", t.commands.to_string());
    print_kpi("Input tokens", format_tokens(t.input_tokens));
    print_kpi("Output tokens", format_tokens(t.output_tokens));
    print_kpi(
        "Tokens saved",
        format!("{} ({:.1}%)", format_tokens(t.saved_tokens), t.saving_pct),
    );
    print_kpi(
        "Avg per command",
        format!(
            "{} tokens saved",
            format_tokens(t.saved_tokens.checked_div(t.commands).unwrap_or(0))
        ),
    );
    if t.prompt_tokens > 0 {
        print_kpi(
            "Prompt cache hit",
            format!(
                "{:.1}% ({} / {})",
                pct(t.cached_tokens, t.prompt_tokens),
                format_tokens(t.cached_tokens),
                format_tokens(t.prompt_tokens)
            ),
        );
    }
    outln!();
    outln!("Token counts are estimated as bytes / 4. The percentage is a tool-output size ratio.");
    outln!("Prompt cache hit includes the first turn and later turns that add new tool output.");
    if cache.any() {
        outln!(
            "Cache guard: rewritten {}, bypassed {}, below threshold {}, rewrite failed {}, history frozen {}.",
            cache.rewritten,
            cache.bypassed,
            cache.below_threshold,
            cache.rewrite_failed,
            cache.frozen
        );
        outln!("Changing level or config during a session can change new-turn bytes and cause one extra cache miss.");
    }
    outln!();

    let by_command = group_by(samples, |s| s.command.clone());
    if !by_command.is_empty() {
        outln!("By Command");
        outln!("{}", "─".repeat(60));
        outln!(
            "{:<24} {:>7} {:>10} {:>8}",
            "Command",
            "Count",
            "Saved",
            "Save%"
        );
        outln!("{}", "─".repeat(60));
        for row in by_command.iter().take(TOP_COMMANDS) {
            outln!(
                "{:<24} {:>7} {:>10} {:>7.1}%",
                truncate(&row.name, 24),
                row.count,
                format_tokens(row.saved_tokens),
                row.saving_pct
            );
        }
        outln!();
    }

    if args.graph {
        print_graph(samples);
    }
    if args.history {
        print_history(samples);
    }
    if args.quota {
        print_quota(&t, &args.tier);
    }
    Ok(())
}

fn print_empty_project() -> Result<(), String> {
    let scope = current_project()?;
    let entries = telemetry::load_entries()?;
    let missing_cwd = entries.iter().filter(|e| e.cwd.is_empty()).count();
    outln!("No tracking data for this project.");
    outln!("Scope: {}", scope);
    if entries.is_empty() {
        outln!(
            "Run Codex through token-saver to start recording savings in {}.",
            telemetry::log_path().display()
        );
    } else if missing_cwd == entries.len() {
        outln!(
            "{} recorded requests have no cwd, so --project cannot include them.",
            entries.len()
        );
        outln!("New Codex requests through token-saver will record cwd.");
    } else {
        outln!(
            "{} recorded requests are outside this project scope.",
            entries.len()
        );
        if missing_cwd > 0 {
            outln!(
                "{} of them have no cwd and are excluded from --project.",
                missing_cwd
            );
        }
    }
    Ok(())
}

fn print_period_table(title: &str, rows: &[PeriodRow]) {
    outln!("{}", title);
    outln!("{}", "═".repeat(64));
    outln!(
        "{:<12} {:>7} {:>10} {:>10} {:>10} {:>7}",
        "Period",
        "Cmds",
        "Input",
        "Output",
        "Saved",
        "Save%"
    );
    outln!("{}", "─".repeat(64));
    let mut total = Totals::default();
    for row in rows {
        outln!(
            "{:<12} {:>7} {:>10} {:>10} {:>10} {:>6.1}%",
            row.period,
            row.commands,
            format_tokens(row.input_tokens),
            format_tokens(row.output_tokens),
            format_tokens(row.saved_tokens),
            row.saving_pct
        );
        total.commands += row.commands;
        total.original_chars += row.original_chars;
        total.compacted_chars += row.compacted_chars;
        total.input_tokens += row.input_tokens;
        total.output_tokens += row.output_tokens;
        total.saved_tokens += row.saved_tokens;
    }
    let save_pct = pct(
        total.original_chars.saturating_sub(total.compacted_chars),
        total.original_chars,
    );
    outln!("{}", "─".repeat(64));
    outln!(
        "{:<12} {:>7} {:>10} {:>10} {:>10} {:>6.1}%",
        "TOTAL",
        total.commands,
        format_tokens(total.input_tokens),
        format_tokens(total.output_tokens),
        format_tokens(total.saved_tokens),
        save_pct
    );
    outln!();
}

fn print_graph(samples: &[Sample]) {
    let cutoff = Local::now().timestamp() - GRAPH_DAYS * 24 * 3600;
    let mut by_day: BTreeMap<String, usize> = BTreeMap::new();
    for s in samples.iter().filter(|s| s.ts >= cutoff) {
        let saved =
            estimate_tokens(s.original_chars).saturating_sub(estimate_tokens(s.compacted_chars));
        *by_day.entry(period_key(s.ts, PeriodKind::Day)).or_insert(0) += saved;
    }
    if by_day.is_empty() {
        return;
    }
    outln!("Daily Savings (last 30 days)");
    outln!("{}", "─".repeat(60));
    let max_val = by_day.values().copied().max().unwrap_or(1).max(1);
    for (date, value) in by_day {
        let date_short = if date.len() >= 10 {
            &date[5..10]
        } else {
            &date
        };
        let bar_len = ((value as f64 / max_val as f64) * 40.0) as usize;
        outln!(
            "{} │{}{} {}",
            date_short,
            "█".repeat(bar_len),
            " ".repeat(40 - bar_len),
            format_tokens(value)
        );
    }
    outln!();
}

fn print_history(samples: &[Sample]) {
    if samples.is_empty() {
        return;
    }
    outln!("Recent Commands");
    outln!("{}", "─".repeat(60));
    let start = samples.len().saturating_sub(HISTORY_LIMIT);
    for s in &samples[start..] {
        let time = Local
            .timestamp_opt(s.ts, 0)
            .single()
            .map(|dt| dt.format("%m-%d %H:%M").to_string())
            .unwrap_or_else(|| "-".to_string());
        let saved =
            estimate_tokens(s.original_chars).saturating_sub(estimate_tokens(s.compacted_chars));
        let save_pct = pct(
            s.original_chars.saturating_sub(s.compacted_chars),
            s.original_chars,
        );
        outln!(
            "{} {:<25} -{:.0}% ({})",
            time,
            truncate(&s.command, 25),
            save_pct,
            format_tokens(saved)
        );
    }
    outln!();
}

fn print_quota(t: &Totals, tier: &str) {
    const ESTIMATED_PRO_MONTHLY: usize = 6_000_000;
    let (quota_tokens, tier_name) = match tier {
        "pro" => (ESTIMATED_PRO_MONTHLY, "Pro ($20/mo)"),
        "5x" => (ESTIMATED_PRO_MONTHLY * 5, "Max 5x ($100/mo)"),
        _ => (ESTIMATED_PRO_MONTHLY * 20, "Max 20x ($200/mo)"),
    };
    let quota_pct = if quota_tokens > 0 {
        t.saved_tokens as f64 * 100.0 / quota_tokens as f64
    } else {
        0.0
    };
    outln!("Monthly Quota Analysis");
    outln!("{}", "─".repeat(60));
    print_kpi("Subscription tier", tier_name.to_string());
    print_kpi("Estimated monthly quota", format_tokens(quota_tokens));
    print_kpi("Tokens saved (lifetime)", format_tokens(t.saved_tokens));
    print_kpi("Quota preserved", format!("{:.1}%", quota_pct));
    outln!();
    outln!("Note: Heuristic estimate based on RTK-style monthly quota math.");
    outln!("      Actual limits use rolling windows, not monthly caps.");
    outln!();
}

const RECALL_FAILED_COMPACTOR: &str = "recall_failed";

fn is_error_fallback(compactor: &str) -> bool {
    compactor == RECALL_FAILED_COMPACTOR || compactor.ends_with("/error")
}

fn group_failures_by_primary(args: &GainArgs) -> Result<Vec<GroupRow>, String> {
    let entries = telemetry::load_entries()?;
    let scope = if args.project {
        Some(current_project()?)
    } else {
        None
    };
    let mut samples = Vec::new();
    for entry in entries {
        if let Some(scope) = scope.as_deref() {
            if !cwd_in_project(&entry.cwd, scope) {
                continue;
            }
        }
        for tr in &entry.tool_results {
            let compactor = if tr.compactor.is_empty() {
                "passthrough"
            } else {
                tr.compactor.as_str()
            };
            if compactor != "passthrough" {
                continue;
            }
            samples.push(Sample {
                ts: entry.timestamp,
                command: primary_command_key(tr),
                tool_name: tr.tool_name.clone(),
                compactor: "passthrough".to_string(),
                original_chars: tr.original_chars,
                compacted_chars: tr.compacted_chars,
                prompt_tokens: 0,
                cached_tokens: 0,
                passthrough_reason: passthrough_reason_key(tr),
            });
        }
    }
    let mut rows = group_by(&samples, |s| s.command.clone());
    rows.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.name.cmp(&b.name)));
    Ok(rows)
}

#[derive(Clone, Debug, Serialize)]
struct FailureCharRow {
    name: String,
    count: usize,
    original_chars: usize,
}

fn group_failures_by_primary_chars(args: &GainArgs) -> Result<Vec<FailureCharRow>, String> {
    let entries = telemetry::load_entries()?;
    let scope = if args.project {
        Some(current_project()?)
    } else {
        None
    };
    let mut map: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for entry in entries {
        if let Some(scope) = scope.as_deref() {
            if !cwd_in_project(&entry.cwd, scope) {
                continue;
            }
        }
        for tr in &entry.tool_results {
            let compactor = if tr.compactor.is_empty() {
                "passthrough"
            } else {
                tr.compactor.as_str()
            };
            if compactor != "passthrough" {
                continue;
            }
            let slot = map.entry(primary_command_key(tr)).or_insert((0, 0));
            slot.0 += 1;
            slot.1 += tr.original_chars;
        }
    }
    let mut rows: Vec<FailureCharRow> = map
        .into_iter()
        .map(|(name, (count, original_chars))| FailureCharRow {
            name,
            count,
            original_chars,
        })
        .collect();
    rows.sort_by(|a, b| {
        b.original_chars
            .cmp(&a.original_chars)
            .then_with(|| b.count.cmp(&a.count))
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(rows)
}

fn group_failures_by_reason(samples: &[Sample]) -> Vec<GroupRow> {
    let mut rows = group_by(samples, |s| {
        if s.passthrough_reason.is_empty() {
            "unspecified".to_string()
        } else {
            s.passthrough_reason.clone()
        }
    });
    rows.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.name.cmp(&b.name)));
    rows
}

fn render_failures(samples: &[Sample], args: &GainArgs) -> Result<(), String> {
    let failed: Vec<Sample> = samples
        .iter()
        .filter(|s| s.compactor == "passthrough")
        .cloned()
        .collect();
    let error_fallbacks: Vec<Sample> = samples
        .iter()
        .filter(|s| is_error_fallback(&s.compactor))
        .cloned()
        .collect();
    if args.format == "json" {
        let rows = group_by(&failed, |s| s.command.clone());
        let primary_rows = group_failures_by_primary(args)?;
        let primary_char_rows = group_failures_by_primary_chars(args)?;
        let reason_rows = group_failures_by_reason(&failed);
        let mut error_rows = group_by(&error_fallbacks, |s| s.compactor.clone());
        error_rows.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.name.cmp(&b.name)));
        outln!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "total": failed.len(),
                "by_command": rows,
                "by_primary_command": primary_rows,
                "by_primary_command_chars": primary_char_rows,
                "by_reason": reason_rows,
                "error_fallback_total": error_fallbacks.len(),
                "error_fallback_by_compactor": error_rows,
            }))
            .map_err(|e| e.to_string())?
        );
        return Ok(());
    }
    if failed.is_empty() && error_fallbacks.is_empty() {
        outln!("No passthrough tool results recorded.");
        outln!("No error fallback tool results recorded.");
        return Ok(());
    }
    if !failed.is_empty() {
        outln!("Passthrough Tool Results");
        outln!("{}", "═".repeat(60));
        print_kpi("Total passthrough", failed.len().to_string());
        outln!();
        outln!("Top Commands (by frequency)");
        outln!("{}", "─".repeat(60));
        let mut rows = group_failures_by_primary(args)?;
        rows.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.name.cmp(&b.name)));
        let limit = if args.all_commands {
            rows.len()
        } else {
            TOP_COMMANDS
        };
        for row in rows.iter().take(limit) {
            outln!("  {:>4}x  {}", row.count, row.name);
        }
        outln!();
        outln!("Top Commands (by chars)");
        outln!("{}", "─".repeat(60));
        let char_rows = group_failures_by_primary_chars(args)?;
        for row in char_rows.iter().take(limit) {
            outln!(
                "  {:>8}c  {:>4}x  {}",
                row.original_chars,
                row.count,
                row.name
            );
        }
        outln!();
        outln!("By Reason");
        outln!("{}", "─".repeat(60));
        for row in group_failures_by_reason(&failed)
            .iter()
            .take(if args.all_commands {
                usize::MAX
            } else {
                TOP_COMMANDS
            })
        {
            outln!("  {:>4}x  {}", row.count, row.name);
        }
        outln!();
        outln!("Recent Passthrough (last 10)");
        outln!("{}", "─".repeat(60));
        let start = failed.len().saturating_sub(HISTORY_LIMIT);
        for s in &failed[start..] {
            if s.passthrough_reason.is_empty() || s.passthrough_reason == "unspecified" {
                outln!("  {}", s.command);
            } else {
                outln!("  {}  [{}]", s.command, s.passthrough_reason);
            }
        }
        outln!();
    } else {
        outln!("No passthrough tool results recorded.");
        outln!();
    }
    outln!("Error Fallback Tool Results");
    outln!("{}", "═".repeat(60));
    print_kpi("Total error fallback", error_fallbacks.len().to_string());
    if error_fallbacks.is_empty() {
        outln!();
        outln!("No error fallback tool results recorded.");
        return Ok(());
    }
    outln!();
    outln!("By Compactor (by frequency)");
    outln!("{}", "─".repeat(60));
    let mut rows = group_by(&error_fallbacks, |s| s.compactor.clone());
    rows.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.name.cmp(&b.name)));
    for row in rows.iter().take(TOP_COMMANDS) {
        outln!("  {:>4}x  {}", row.count, row.name);
    }
    outln!();
    outln!("Recent Error Fallbacks (last 10)");
    outln!("{}", "─".repeat(60));
    let start = error_fallbacks.len().saturating_sub(HISTORY_LIMIT);
    for s in &error_fallbacks[start..] {
        outln!("  {}  [{}]", s.command, s.compactor);
    }
    Ok(())
}

fn render_attribution(samples: &[Sample], args: &GainArgs) -> Result<(), String> {
    let mut sections = Vec::new();
    if args.by_method {
        sections.push(("By Method", group_by(samples, |s| s.compactor.clone())));
    }
    if args.by_rule {
        sections.push(("By Rule", group_by(samples, |s| s.compactor.clone())));
    }
    if args.by_layer {
        sections.push(("By Layer", group_by(samples, |s| s.tool_name.clone())));
    }
    if args.format == "json" {
        let mut out = serde_json::Map::new();
        for (title, rows) in &sections {
            let key = title.to_ascii_lowercase().replace(' ', "_");
            out.insert(key, serde_json::to_value(rows).map_err(|e| e.to_string())?);
        }
        outln!(
            "{}",
            serde_json::to_string_pretty(&serde_json::Value::Object(out))
                .map_err(|e| e.to_string())?
        );
        return Ok(());
    }
    for (title, rows) in sections {
        outln!("{}", title);
        outln!("{}", "─".repeat(60));
        if rows.is_empty() {
            outln!("  (no data)");
            outln!();
            continue;
        }
        for row in rows {
            outln!(
                "  {:<28} {:>6} calls  {:>10} saved  ({:.0}%)",
                truncate(&row.name, 28),
                row.count,
                format_tokens(row.saved_tokens),
                row.saving_pct
            );
        }
        outln!();
    }
    Ok(())
}

fn render_json(
    samples: &[Sample],
    args: &GainArgs,
    extra_prompt: usize,
    extra_cached: usize,
    cache: &CacheStats,
) -> Result<(), String> {
    let mut t = totals(samples);
    t.prompt_tokens += extra_prompt;
    t.cached_tokens += extra_cached;
    let mut out = serde_json::Map::new();
    out.insert(
        "summary".to_string(),
        serde_json::json!({
            "total_commands": t.commands,
            "total_input": t.input_tokens,
            "total_output": t.output_tokens,
            "total_saved": t.saved_tokens,
            "avg_savings_pct": t.saving_pct,
            "total_original_chars": t.original_chars,
            "total_compacted_chars": t.compacted_chars,
            "prompt_tokens": t.prompt_tokens,
            "cached_tokens": t.cached_tokens,
            "cache_hit_pct": pct(t.cached_tokens, t.prompt_tokens),
            "rewritten_requests": cache.rewritten,
            "cache_bypassed_requests": cache.bypassed,
            "below_threshold_requests": cache.below_threshold,
            "rewrite_failed_requests": cache.rewrite_failed,
            "history_frozen_requests": cache.frozen,
        }),
    );
    out.insert(
        "by_command".to_string(),
        serde_json::to_value(group_by(samples, |s| s.command.clone()))
            .map_err(|e| e.to_string())?,
    );
    if args.history {
        let start = samples.len().saturating_sub(HISTORY_LIMIT);
        let history: Vec<HistoryRow> = samples[start..]
            .iter()
            .map(|s| HistoryRow {
                ts: s.ts,
                command: s.command.clone(),
                saved_tokens: estimate_tokens(s.original_chars)
                    .saturating_sub(estimate_tokens(s.compacted_chars)),
                saving_pct: pct(
                    s.original_chars.saturating_sub(s.compacted_chars),
                    s.original_chars,
                ),
            })
            .collect();
        out.insert(
            "history".to_string(),
            serde_json::to_value(history).map_err(|e| e.to_string())?,
        );
    }
    if args.all || args.daily {
        out.insert(
            "daily".to_string(),
            serde_json::to_value(period_rows(samples, PeriodKind::Day))
                .map_err(|e| e.to_string())?,
        );
    }
    if args.all || args.weekly {
        out.insert(
            "weekly".to_string(),
            serde_json::to_value(period_rows(samples, PeriodKind::Week))
                .map_err(|e| e.to_string())?,
        );
    }
    if args.all || args.monthly {
        out.insert(
            "monthly".to_string(),
            serde_json::to_value(period_rows(samples, PeriodKind::Month))
                .map_err(|e| e.to_string())?,
        );
    }
    outln!(
        "{}",
        serde_json::to_string_pretty(&serde_json::Value::Object(out)).map_err(|e| e.to_string())?
    );
    Ok(())
}

fn render_csv(samples: &[Sample], args: &GainArgs) -> Result<(), String> {
    if args.all || args.daily || args.weekly || args.monthly {
        if args.all || args.daily {
            print_period_csv("daily", &period_rows(samples, PeriodKind::Day));
        }
        if args.all || args.weekly {
            print_period_csv("weekly", &period_rows(samples, PeriodKind::Week));
        }
        if args.all || args.monthly {
            print_period_csv("monthly", &period_rows(samples, PeriodKind::Month));
        }
        return Ok(());
    }
    outln!("command,count,saved_tokens,saving_pct");
    for row in group_by(samples, |s| s.command.clone()) {
        outln!(
            "{},{},{},{:.1}",
            csv_escape(&row.name),
            row.count,
            row.saved_tokens,
            row.saving_pct
        );
    }
    Ok(())
}

fn print_period_csv(kind: &str, rows: &[PeriodRow]) {
    outln!("kind,period,commands,input_tokens,output_tokens,saved_tokens,saving_pct");
    for row in rows {
        outln!(
            "{},{},{},{},{},{},{:.1}",
            kind,
            row.period,
            row.commands,
            row.input_tokens,
            row.output_tokens,
            row.saved_tokens,
            row.saving_pct
        );
    }
}

fn print_kpi(label: &str, value: String) {
    outln!("{:<20} {}", label, value);
}

fn estimate_tokens(bytes: usize) -> usize {
    if bytes == 0 {
        0
    } else {
        bytes.div_ceil(4)
    }
}

fn pct(saved: usize, original: usize) -> f64 {
    if original == 0 {
        0.0
    } else {
        saved as f64 * 100.0 / original as f64
    }
}

fn format_tokens(n: usize) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}K", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

fn truncate(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.to_string();
    }
    let mut out: String = text.chars().take(width.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn csv_escape(text: &str) -> String {
    if text.contains(',') || text.contains('"') || text.contains('\n') {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::telemetry::ToolResult;
    use chrono::TimeZone;

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    fn tr(tool: &str, input: &str, compactor: &str) -> ToolResult {
        ToolResult {
            tool_use_id: "id".to_string(),
            tool_name: tool.to_string(),
            input_summary: input.to_string(),
            original_chars: 0,
            compacted_chars: 0,
            saving_pct: 0,
            compactor: compactor.to_string(),
            file_path: String::new(),
            read_range: None,
            recall_id: String::new(),
            recall_error: String::new(),
            passthrough_reason: String::new(),
        }
    }

    fn sample_with_ts(ts: i64, command: &str, orig: usize, comp: usize) -> Sample {
        Sample {
            ts,
            command: command.to_string(),
            tool_name: "Bash".to_string(),
            compactor: "git_status".to_string(),
            original_chars: orig,
            compacted_chars: comp,
            prompt_tokens: 0,
            cached_tokens: 0,
            passthrough_reason: String::new(),
        }
    }

    fn parse_err(items: &[&str]) -> String {
        match parse_args(&args(items)) {
            Err(e) => e,
            Ok(_) => panic!("expected parse error for {:?}", items),
        }
    }

    #[test]
    fn parse_args_covers_flags_and_inline_values() {
        let parsed = parse_args(&args(&[
            "--project",
            "-g",
            "-H",
            "-q",
            "--tier=pro",
            "-d",
            "-w",
            "-m",
            "-a",
            "--format=json",
            "-F",
            "--by-method",
            "--by-rule",
            "--by-layer",
            "--reset",
            "--yes",
            "--watch",
            "--text",
        ]))
        .unwrap();
        assert!(!parsed.help);
        assert!(parsed.unsupported.is_none());
        let a = parsed.args;
        assert!(a.project && a.graph && a.history && a.quota);
        assert_eq!(a.tier, "pro");
        assert!(a.daily && a.weekly && a.monthly && a.all);
        assert_eq!(a.format, "json");
        assert!(a.failures && a.by_method && a.by_rule && a.by_layer);
        assert!(a.reset && a.yes && a.watch && a.text);

        let short = parse_args(&args(&["-p", "-f", "csv", "-t", "5x"]))
            .unwrap()
            .args;
        assert!(short.project);
        assert_eq!(short.format, "csv");
        assert_eq!(short.tier, "5x");

        let inline = parse_args(&args(&["-f=json", "-t=20x"])).unwrap().args;
        assert_eq!(inline.format, "json");
        assert_eq!(inline.tier, "20x");
    }

    #[test]
    fn parse_args_rejects_invalid_and_marks_help_unsupported() {
        assert!(parse_err(&["--bogus"]).contains("flag provided but not defined: -bogus"));
        assert!(parse_err(&["positional"]).contains("unexpected argument"));
        assert!(parse_err(&["--format", "xml"]).contains("invalid format"));
        assert!(parse_err(&["--tier", "ultra"]).contains("invalid tier"));
        assert!(parse_err(&["--format"]).contains("flag needs an argument"));
        assert!(parse_err(&["--tier"]).contains("flag needs an argument"));

        for name in ["recalls", "by-pipeline", "shadow"] {
            let flag = format!("--{}", name);
            let parsed = parse_args(&args(&[flag.as_str()])).unwrap();
            assert_eq!(parsed.unsupported, Some(flag));
        }
        let parsed = parse_args(&args(&["--pipeline", "foo"])).unwrap();
        assert_eq!(parsed.unsupported.as_deref(), Some("--pipeline"));
        let parsed = parse_args(&args(&["--pipeline"])).unwrap();
        assert_eq!(parsed.unsupported.as_deref(), Some("--pipeline"));

        let parsed = parse_args(&args(&["--help", "--recalls", "--reset"])).unwrap();
        assert!(parsed.help);
        assert_eq!(parsed.unsupported.as_deref(), Some("--recalls"));
    }

    #[test]
    fn token_math_and_output_helpers() {
        assert_eq!(estimate_tokens(0), 0);
        assert_eq!(estimate_tokens(1), 1);
        assert_eq!(estimate_tokens(4), 1);
        assert_eq!(estimate_tokens(5), 2);
        assert_eq!(format_tokens(999), "999");
        assert_eq!(format_tokens(1_000), "1.0K");
        assert_eq!(format_tokens(1_500), "1.5K");
        assert_eq!(format_tokens(2_000_000), "2.0M");
        assert_eq!(pct(0, 0), 0.0);
        assert_eq!(pct(50, 200), 25.0);
        assert_eq!(truncate("short", 10), "short");
        let long = "abcdefghijklmnopqrstuvwxyz";
        assert_eq!(truncate(long, 24), format!("{}…", &long[..23]));
        assert_eq!(truncate(long, 24).chars().count(), 24);
        assert_eq!(csv_escape("plain"), "plain");
        assert_eq!(csv_escape("a,b"), "\"a,b\"");
        assert_eq!(csv_escape("a\"b"), "\"a\"\"b\"");
        assert_eq!(csv_escape("a\nb"), "\"a\nb\"");
    }

    #[test]
    fn command_key_normalizes_shell_commands_and_fallbacks() {
        let cases = [
            ("git -C /repo status", "git status"),
            ("git --no-pager -C /repo status", "git status"),
            ("timeout 20 mvn test", "mvn test"),
            ("pytest tests/test_a.py", "pytest"),
            ("python -m pytest", "pytest"),
            ("uv run pytest", "pytest"),
            ("npm --prefix ./app test", "npm test"),
            ("docker ps", "docker ps"),
        ];
        for (cmd, want) in cases {
            assert_eq!(command_key(&tr("Bash", cmd, "x")), want, "cmd {}", cmd);
        }
        assert_eq!(command_key(&tr("Read", "ignored", "x")), "Read");
        assert_eq!(command_key(&tr("Bash", "", "x")), "Bash");
        assert_eq!(command_key(&tr("", "", "x")), "unknown");
        let compound = format!("git status; {}", "x".repeat(60));
        let fallback = command_key(&tr("Bash", &compound, "x"));
        assert_eq!(fallback.chars().count(), 40);
        assert!(fallback.ends_with('…'));
    }

    #[test]
    fn error_fallback_compactors_are_recognized() {
        assert!(is_error_fallback("recall_failed"));
        assert!(is_error_fallback("git_status/error"));
        assert!(!is_error_fallback("passthrough"));
        assert!(!is_error_fallback("git_status"));
        assert!(!is_error_fallback("error"));
    }

    #[test]
    fn samples_from_entry_counts_each_tool_result() {
        let entry = Entry {
            timestamp: 1234,
            cwd: "/repo".to_string(),
            tool_results: vec![tr("Bash", "git status", ""), tr("Read", "", "read")],
            ..Entry::default()
        };
        let samples = samples_from_entry(&entry);
        assert_eq!(samples.len(), 2);
        assert_eq!(samples[0].ts, 1234);
        assert_eq!(samples[0].command, "git status");
        assert_eq!(samples[0].compactor, "passthrough");
        assert_eq!(samples[1].command, "Read");
        assert_eq!(samples[1].compactor, "read");
    }

    #[test]
    fn totals_grouping_sorting_and_periods() {
        let samples = vec![
            sample_with_ts(0, "b", 400, 200),
            sample_with_ts(0, "a", 400, 200),
            sample_with_ts(0, "c", 800, 400),
            sample_with_ts(0, "a", 40, 0),
        ];
        let rows = group_by(&samples, |s| s.command.clone());
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].name, "c");
        assert_eq!(rows[1].name, "a");
        assert_eq!(rows[2].name, "b");
        assert_eq!(rows[1].count, 2);
        assert_eq!(
            rows[1].saved_tokens,
            estimate_tokens(440) - estimate_tokens(200)
        );
        assert_eq!(rows[2].saving_pct, 50.0);

        let t = totals(&samples);
        assert_eq!(t.commands, 4);
        assert_eq!(
            t.input_tokens,
            estimate_tokens(400) * 2 + estimate_tokens(800) + estimate_tokens(40)
        );
        assert_eq!(
            t.output_tokens,
            estimate_tokens(200) * 2 + estimate_tokens(400)
        );
        assert_eq!(t.saved_tokens, t.input_tokens - t.output_tokens);
        assert!((t.saving_pct - (840.0 * 100.0 / 1640.0)).abs() < 1e-9);
        let empty = totals(&[]);
        assert_eq!(empty.commands, 0);
        assert_eq!(empty.saving_pct, 0.0);

        let monday = Local
            .with_ymd_and_hms(2026, 12, 28, 12, 0, 0)
            .single()
            .unwrap();
        let sunday = Local
            .with_ymd_and_hms(2027, 1, 3, 12, 0, 0)
            .single()
            .unwrap();
        assert_eq!(
            period_key(monday.timestamp(), PeriodKind::Day),
            "2026-12-28"
        );
        assert_eq!(
            period_key(monday.timestamp(), PeriodKind::Week),
            "2026-12-28"
        );
        assert_eq!(
            period_key(sunday.timestamp(), PeriodKind::Week),
            "2026-12-28"
        );
        assert_eq!(period_key(monday.timestamp(), PeriodKind::Month), "2026-12");
        assert_eq!(period_key(sunday.timestamp(), PeriodKind::Month), "2027-01");
        let period = period_rows(
            &[
                sample_with_ts(monday.timestamp(), "a", 40, 20),
                sample_with_ts(sunday.timestamp(), "b", 80, 40),
            ],
            PeriodKind::Week,
        );
        assert_eq!(period.len(), 1);
        assert_eq!(period[0].period, "2026-12-28");
        assert_eq!(period[0].commands, 2);
    }

    #[test]
    fn primary_command_key_strips_cd_prefix_and_compound_tail() {
        assert_eq!(
            primary_command_key(&tr(
                "Bash",
                "cd /very/long/path && git status; echo ===X; ls",
                "passthrough"
            )),
            "git status"
        );
    }
}
