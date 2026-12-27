# 代码扫描与安全扫描报告（2026-12-27）

- 项目：token-saver（Rust，扫描基线 commit `a189992`，含当日安全修复）
- 扫描范围：`src/` 手写源码（含与变更相关的测试代码）、`scripts/`、`Cargo.toml`/`Cargo.lock`、`.github/workflows/`
- 扫描时间：2026-12-27（修复后复扫）

## 1. 自动工具结果（复扫）

| 工具 | 结果 |
|---|---|
| `cargo clippy --all-targets -- -D warnings` | 通过，0 warning |
| `cargo test --all-targets` | 全部通过（208 + 8 + 19） |
| `cargo audit`（173 个依赖） | 0 漏洞；1 条告警：`chrono 0.4.46` unmaintained（RUSTSEC-2026-0543，无修复版本） |
| `semgrep --config p/security-audit --config p/secrets --config p/rust` | 5 条命中，均为规则误报/测试辅助代码 |
| 硬编码密钥检查 | 未发现 |

## 2. 已修复发现

### [中] zstd 请求体无上限解压
- 位置：`src/proxy/proxy.rs`
- 处理：改为流式解码并限制解压输出为 32MB，超限返回 `413`；非法 zstd 保持原有透传兼容行为。
- 状态：已修复，并补充回归测试。

### [中] 本地代理自动注入 Codex 订阅令牌
- 位置：`src/proxy/proxy.rs`、`src/proxy/codex_auth.rs`、`src/config.rs`、`src/main.rs`
- 处理：凭据注入改为显式 opt-in，新增配置 `codex_auth`（默认 `false`）与 CLI 参数 `--codex-auth`；默认不再读取或附加 `auth.json` 令牌。
- 状态：已修复，并更新配置文档与测试。

### [中低] `env --host` 输出未转义
- 位置：`src/main.rs`
- 处理：校验 host 为合法 IPv4/IPv6/域名，并对导出的 URL 做 shell 引号转义。
- 状态：已修复，并补充非法 host 与转义测试。

### [低] 遥测与 dump 文件权限宽松
- 位置：`src/telemetry.rs`、`src/proxy/dump.rs`
- 处理：Unix 下目录设为 `0700`、文件设为 `0600`，与 recall 归档权限对齐；已有目录与文件也会收紧权限。
- 状态：已修复，并更新日志文档。

### [低] 上游 URL 直接拼接请求路径
- 位置：`src/proxy/proxy.rs`
- 处理：拒绝包含 `..`/`.` 段、编码点段、反斜杠或控制字符的请求路径，返回 `400`。
- 状态：已修复，并补充路径校验测试。

### [低] release 工作流权限过宽
- 位置：`.github/workflows/release.yml`
- 处理：顶层权限降为 `contents: read`，仅 `release` 作业授予 `contents: write`。
- 状态：已修复。

## 3. 剩余告警（可接受项归档）

以下告警经复核不影响安全，记为可接受项，后续复扫时按此口径处理。

| 项目 | 位置/来源 | 告警 | 接受原因 | 复查触发条件 |
|---|---|---|---|---|
| 依赖维护状态 | `chrono 0.4.46`（`cargo audit`） | `RUSTSEC-2026-0543` unmaintained | 当前无修复版本；无已知漏洞，仅维护状态提示；时间戳用途不涉及安全边界 | `chrono` 发布修复版本或新增漏洞公告时重新评估 |
| CLI 参数解析 | `src/main.rs:61`、`src/main.rs:513`（Semgrep `rust.lang.security.args.args`） | 规则提示 `std::env::args` 不可用于安全判断 | 仅用于解析 CLI 参数和识别程序名，不用于鉴权、权限或安全决策 | 若参数被用于安全判断时改为可信来源 |
| 测试临时目录 | `src/proxy/tests.rs:110`、`src/recall.rs:37,369`（Semgrep `rust.lang.security.temp-dir.temp-dir`） | 测试代码使用 `std::env::temp_dir` | 仅位于 `#[cfg(test)]` 测试辅助代码；目录名含 PID 与递增计数且测试结束清理，不进入生产逻辑 | 若生产代码引入临时目录逻辑时按安全创建方式评审 |

## 4. 正面项

- 生产代码无 `unsafe`、无 `Command::new`/shell 执行；压缩器均为纯字符串处理，并通过 `catch_unwind` 兜底 panic（`src/compact/registry.rs`）。
- recall 归档实现规范：严格十六进制 ID 校验、`create_new(true)` + 0600/0700、文件锁、TTL 与容量裁剪（`src/recall.rs`）。
- 请求体 32 MB 上限、解压输出 32 MB 上限、响应 usage tap 16 MB 上限、仅绑定 loopback。
- 安装/恢复脚本使用 `set -eu`、引号包裹 heredoc、`mktemp`、`install -m 755`，未见明显注入。
- 依赖审计无已知漏洞，无硬编码密钥。

## 5. 环境备注

本机 `PATH` 未包含 `~/.cargo/bin`，直接运行 `cargo test` 会因找不到 `rustc` 报错（`could not execute process rustc -vV`）；使用 `PATH="$HOME/.cargo/bin:$PATH" cargo test --all-targets` 可正常执行。此为环境问题，非项目缺陷。
