# Token Saver

本地代理，用于在请求发往模型之前压缩 coding agent 的工具输出，减少无效 token 消耗。项目使用 Rust 编写，配置和启动都以 CLI 为主。

> 当前版本仅针对 **Codex CLI** 使用场景整理和验证。

## 当前支持范围

- 仅适用于 Codex CLI，请求走 OpenAI Responses API（`/v1/responses`）。
- 只提供本地代理端口和 CLI，不包含前端页面（没有 `/ui`、`/api/stats`）。
- Claude Code 或其它客户端的协议处理代码仍保留在仓库中，但当前不保证可用，也不作为推荐用法。

## 工作方式

```text
Codex CLI
   │  OPENAI_BASE_URL=http://127.0.0.1:8081/v1
   ▼
token-saver
   │  读取 tool output
   │  识别 Codex exec_command 外层的 Chunk ID / Output 信封
   │  压缩执行输出
   │  还原信封
   ▼
上游 API
```

代理会处理请求中的历史 tool 输出：压缩后的内容仍随请求发送，但统计和调试记录只针对当轮新产生的工具结果。

## 快速开始

1. 构建：

```bash
cargo build --release --bin token-saver
```

2. 启动代理（默认监听 `127.0.0.1:8081`）：

```bash
./target/release/token-saver --port 8081
```

3. 让 Codex 指向本地端口：

```bash
export OPENAI_BASE_URL=http://127.0.0.1:8081/v1
```

也可以直接使用环境变量辅助命令：

```bash
eval "$(./target/release/token-saver env --port 8081)"
```

然后照常运行 `codex`。

## 作为 systemd 用户服务运行（Linux）

长期使用时建议把二进制安装到用户目录，并交给 systemd 管理：

1. 安装二进制并写入配置：

```bash
install -Dm755 target/release/token-saver ~/.local/bin/token-saver
mkdir -p ~/.config/token-saver
cat > ~/.config/token-saver/config.json <<'EOF'
{
  "upstream": "http://127.0.0.1:3425",
  "port": 8082,
  "verbose": false,
  "dump_dir": "",
  "level": 2
}
EOF
```

`upstream` 和 `port` 按实际环境修改，`port` 不能与已有服务冲突。

2. 创建用户服务单元 `~/.config/systemd/user/token-saver.service`：

```ini
[Unit]
Description=token-saver -- Codex/Claude tool-output compaction proxy
After=network-online.target

[Service]
Type=simple
ExecStart=%h/.local/bin/token-saver --config %h/.config/token-saver/config.json
Restart=on-failure
RestartSec=2

[Install]
WantedBy=default.target
```

3. 启用并启动：

```bash
systemctl --user daemon-reload
systemctl --user enable --now token-saver.service
systemctl --user status token-saver.service
curl -s http://127.0.0.1:8082/health
```

4. 日常管理：

```bash
systemctl --user restart token-saver.service
systemctl --user stop token-saver.service
journalctl --user -u token-saver.service -f
```

用户级服务默认在用户登录后启动；如需开机即运行（无需登录），执行 `loginctl enable-linger $USER`。

更新版本时重新构建并执行 `install -Dm755 target/release/token-saver ~/.local/bin/token-saver`，再重启服务即可。

## 使用示例

### 启动、健康检查并执行 Codex 任务

```bash
# 终端 1：启动本地代理
./target/release/token-saver --port 8081

# 终端 2：确认端口可访问
curl -s http://127.0.0.1:8081/health
# {"status":"ok","service":"token-saver","version":"2026.12.25.22.46.20","upstream":"","level":2}

# 把 Codex 的请求指向代理
eval "$(./target/release/token-saver env --port 8081)"
echo "$OPENAI_BASE_URL"
# http://127.0.0.1:8081/v1

# 正常使用 Codex
codex "整理这个仓库的目录结构"
```

### 固定上游并开启调试转储

```bash
./target/release/token-saver \
  --port 8081 \
  --upstream https://api.openai.com \
  --verbose \
  --dump-compacted /tmp/token-saver-dump
```

运行一次 Codex 任务后，`/tmp/token-saver-dump` 中会生成每次工具调用的三份文件：

```bash
ls /tmp/token-saver-dump
# 20261225T150000-000-Bash-call_demo.orig.txt
# 20261225T150000-000-Bash-call_demo.comp.txt
# 20261225T150000-000-Bash-call_demo.meta.json

# 对比压缩前后内容
diff -u /tmp/token-saver-dump/*.orig.txt /tmp/token-saver-dump/*.comp.txt
```

### 查看压缩效果

每次处理完请求都会向 `~/.cache/token-saver/proxy.jsonl` 追加一行记录，可以直接用 `jq` 查看：

```bash
tail -n 1 ~/.cache/token-saver/proxy.jsonl | jq \
  '{path, turn_index, level, total_original_chars, total_compacted_chars, total_saving_pct, tool: .tool_results[0]}'
```

示例输出：

```json
{
  "path": "/v1/responses",
  "turn_index": 1,
  "level": 2,
  "total_original_chars": 277,
  "total_compacted_chars": 102,
  "total_saving_pct": 64,
  "tool": {
    "tool_use_id": "call_demo",
    "tool_name": "Bash",
    "input_summary": "git status",
    "original_chars": 277,
    "compacted_chars": 102,
    "saving_pct": 64,
    "compactor": "git_status"
  }
}
```

### 查看 CLI 帮助

```bash
./target/release/token-saver --help
./target/release/token-saver env --help
./target/release/token-saver --version
```

## 配置

配置优先级：命令行参数 > 配置文件 > 内置默认值。

默认配置文件路径：`$XDG_CONFIG_HOME/token-saver/config.json`，未设置 XDG 时使用 `~/.config/token-saver/config.json`。文件不存在时直接使用默认值。

```json
{
  "upstream": "",
  "port": 8081,
  "verbose": false,
  "dump_dir": "",
  "level": 2
}
```

- `upstream`：留空时根据请求路径自动选择上游；也可以固定为例如 `https://api.openai.com`。
- `port`：代理监听端口，默认 `8081`。
- `verbose`：打印请求转发日志。
- `dump_dir`：调试目录，非空时保存每次工具输出的原始内容、压缩后内容和元信息。
- `level`：压缩级别，`0` 到 `4`，默认 `2`。数字越大保留越少。`0` 全部透传；`1` 使用更宽松的上限；`2` 保持当前默认阈值；`3` 收紧上限，并对未匹配输出做 ANSI / 进度条 / 相邻重复行清理；`4` 在 `3` 的基础上截断未匹配的超长日志。`cat` / `sed` / `nl` / `head` 以及源码 `tail` 在各级都保持透传。

常用 CLI 参数：

```text
token-saver [--config PATH] [--port PORT] [--upstream URL] [--verbose] [--dump-compacted DIR] [--level N]
token-saver env [--host HOST] [--port PORT] [--config PATH]
token-saver --version
```

Codex 订阅登录的用户信息会尝试从 `$CODEX_HOME/auth.json`（默认 `~/.codex/auth.json`）读取。

## 已内置的压缩器

针对 Bash 命令输出。code mode 的 `exec` 会先抽出单条 `exec_command` 或可识别的 MCP 远程 shell 命令，再走同一套压缩器。单一生产者直接压缩；`cd <dir> &&`、环境变量赋值和 `rtk` 前缀可以保留。用 `echo ---` / `echo ===` 分隔的复合命令会按分隔线切开，对每段分别匹配压缩器后再原样拼回分隔线；输出中找不到对应分隔线或段数对不上时整段透传（级别 3/4 仍按未匹配规则清理）。

- `git status`（跳过 `--porcelain` / `-s` 等机器可读格式）
- `git diff`、`git show`
- `git log`（`--oneline` 与完整 log；有 `-n` / `--max-count` 时按该上限保留；`--stat` / `-p` / `--patch` 按 diff 规则处理）
- `git branch`、`git reflog`、`git stash list`
- `ls`（短列表、`-l`、`-R`）
- `grep` / `rg`
- `find`
- `tree`
- `mvn` / `mvnw`、`mvnd`、`gradle` / `gradlew`
- `cargo test` / `build` / `check` / `clippy` / `nextest`
- `pytest`、`go test` / `go build`
- JS 测试、前端构建和包安装
- `make`、`ruff check`、`mypy`、`tsc`、`eslint`、`biome`、`golangci-lint`
- `pip install`、`uv pip install`、`uv sync`
- `journalctl`、`systemctl status` / `list-units`、`docker` / `podman`、`ps`、日志型 `tail`

### 复合命令分段压缩

当复合命令用 `echo ---` / `echo ===` 作为段间分隔标记时，token-saver 会：

- 按顶层 `;` / `&&` / `||` / 换行拆出命令段，只接受 `命令 - 分隔标记 - 命令` 交替结构；`cd <dir> &&` 前缀并入后续命令
- 按输出中独立的 `---` / `===` 行切开输出，要求命令行与输出片段一一对应
- 每段单独复用对应压缩器并沿用当前压缩级别，文件读取段（`cat` / `sed` / `nl` / `head` 等）保持原文，分隔线原样拼回
- 标记缺失、数量或顺序不匹配，以及命令替换、子 shell、花括号、heredoc、后台 `&`、续行等无法可靠切分时整段透传；单段压缩器报错或结果变长时仅该段回退原文，最终不会比原文更长
- 统计中的 `compactor` 记为 `compound`

示例：`git status; echo ---; ls -la` 的输出会按 `---` 切成两段，分别走 `git_status` 与 `ls` 压缩器。

压缩器如果算出的结果比原始输出更长，会放弃改写并原样返回。各级共用同一套匹配和压缩器，只调整保留上限；后续新增命令压缩器按自己的默认上限调用 `Context::limit`，不必改一张全局阈值表。

发行版本号写在仓库根目录的 `VERSION` 文件中，格式为 `YYYY.MM.DD.HH.MM.SS`。`--version` 和 `GET /health` 都使用这个版本号。

尚未实现的 P1 / P2 命令与后续实施顺序见 [docs/requirements-command-coverage.md](docs/requirements-command-coverage.md)。

## 日志与调试

- JSONL 记录：默认写入 `~/.cache/token-saver/proxy.jsonl`。
- 健康检查：`GET /health`。
- 调试转储：使用 `--dump-compacted <dir>` 后，每次工具调用会生成：
  - `<name>.orig.txt`
  - `<name>.comp.txt`
  - `<name>.meta.json`

## 开发

```bash
cargo fmt --all -- --check
cargo test --all-targets
cargo build --release --locked
```

## 许可证

MIT License，详见 [LICENSE](LICENSE)。