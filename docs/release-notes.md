# token-saver 2026.12.25.22.22.23

面向 Codex CLI 的本地压缩代理。

## 本版内容

- 压缩级别 `0` 到 `4`，默认 `2`。CLI `--level` 覆盖配置文件。
- P0 命令压缩：git、ls、grep/rg、find、tree、Maven/mvnd、Gradle、Cargo、pytest、Go、JS 测试与构建、make、lint、pip/uv 安装，以及 journalctl、systemctl、docker/podman、ps、日志型 tail。
- 识别 Codex `exec_command` 信封和可抽出命令的 MCP 远程 shell。
- `cat` / `sed` / `nl` / `head` 以及源码 `tail` 保持透传。

## 版本号

发行版本号取仓库根目录 `VERSION`，格式为 `YYYY.MM.DD.HH.MM.SS`。

推送该格式的标签后，GitHub Actions 会自动构建并发布 Linux x86_64、Windows x86_64 和 macOS arm64 安装包。
