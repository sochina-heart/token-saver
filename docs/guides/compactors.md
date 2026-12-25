# 已内置的压缩器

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

## 复合命令分段压缩

当复合命令用 `echo ---` / `echo ===` 作为段间分隔标记时，token-saver 会：

- 按顶层 `;` / `&&` / `||` / 换行拆出命令段，只接受 `命令 - 分隔标记 - 命令` 交替结构；`cd <dir> &&` 前缀并入后续命令
- 按输出中独立的 `---` / `===` 行切开输出，要求命令行与输出片段一一对应
- 每段单独复用对应压缩器并沿用当前压缩级别，文件读取段（`cat` / `sed` / `nl` / `head` 等）保持原文，分隔线原样拼回
- 标记缺失、数量或顺序不匹配，以及命令替换、子 shell、花括号、heredoc、后台 `&`、续行等无法可靠切分时整段透传；单段压缩器报错或结果变长时仅该段回退原文，最终不会比原文更长
- 统计中的 `compactor` 记为 `compound`

示例：`git status; echo ---; ls -la` 的输出会按 `---` 切成两段，分别走 `git_status` 与 `ls` 压缩器。

压缩器如果算出的结果比原始输出更长，会放弃改写并原样返回。各级共用同一套匹配和压缩器，只调整保留上限；后续新增命令压缩器按自己的默认上限调用 `Context::limit`，不必改一张全局阈值表。

发行版本号写在仓库根目录的 `VERSION` 文件中，格式为 `YYYY.MM.DD.HH.MM.SS`。`--version` 和 `GET /health` 都使用这个版本号。

尚未实现的 P1 / P2 命令与后续实施顺序见 [docs/requirements-command-coverage.md](../requirements-command-coverage.md)，复合命令分段压缩需求与实现记录见 [docs/plans/2026-12-25-compound-command-compaction.md](../plans/2026-12-25-compound-command-compaction.md)。

---

返回 [文档索引](../README.md) · [项目 README](../../README.md)
