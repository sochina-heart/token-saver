# token-saver 版本说明

当前版本为 `2027.01.02.16.54.29`，对应仓库根目录 `VERSION`。

## 2027.01.02.16.54.29

- 日志保留清理不再随每条记录运行，轮转检查使用内存中的文件大小计数，减少请求完成时的文件系统调用。
- 只在支持工具结果的 Messages、Chat Completions 和 Responses API 路径解析请求 JSON；复合命令压缩时避免复制一份重复的工具输入。

## 2026.12.31.14.17.31

- 命令要求 JSON 或输出看起来像 JSON、但正文无法解析时，不再整块透传；级别 4 下超长半截 JSON 改走未匹配截断，并保留省略标记与 `recall_id`。合法 JSON 的 minify、数组截断和无收益透传保持不变。
- 透传结果继续把 `compactor` 记为 `passthrough`，同时写入 `passthrough_reason`。`tks gain --failures` 增加按原始字符量排序和按原因分组；旧日志缺原因时归入 `unspecified`。
- `proxy.jsonl` 达到 8MB 时轮转为 `proxy.jsonl.1` 等归档；归档保留 14 天，当前文件与归档合计上限 64MB。`tks gain` 跨文件汇总，`--reset` 清空当前文件和全部归档。

## 2026.12.29.14.57.31

- `find` 在扩展名计数并列时按扩展名升序排列；超出当前级别上限时截掉排在后面的扩展名，同一输入在不同进程里得到相同压缩字节。
- 带安全分隔标记的复合命令，即使标记前后还有连续命令，也会按标记切开。单命令段继续走原压缩器；同一区间的混合输出不二次切分，只按未匹配规则清理。

## 2026.12.29.11.25.51

- 未匹配的合法 JSON Bash 输出去掉结构空白，保留数字和字符串原文；级别 4 下超长 JSON 数组按元素截断，结果保持可解析。文件正文、`rtk` 和 YAML 仍透传。
- `nice` / `nohup`、常量赋值后的 `"$VAR"` 间接调用、单命令 `for` 循环按内层命令匹配；`###`、中文标签和 `printf '%s\n'` 分隔符可切开复合命令。
- 缺少显式会话键时，cache guard 用 `cwd` 加首条 user 消息指纹区分同目录会话。`tks gain` 汇总改写、熔断和历史冻结次数。

## 2026.12.28.15.01.18

- 带标签的安全 `echo` 分隔标记（如 `===GBK2`、`--- repo status`、`====`、`=== OPS ===`）可切开复合命令，按段压缩可压缩输出；文件读取段保持原文，分隔线原样拼回。
- 级别 4 对未匹配、少行且超过字符阈值的 Bash 输出按字符截断，并保留省略标记与 `recall_id`；`--json` / `--output json` 以及 JSON 正文保持透传。
- JSONL 增加本轮改写、历史冻结、熔断透传、低于改写阈值和改写失败字段；熔断请求也会落盘。旧日志缺这些字段时仍可读取。
- `tks gain --failures` 文本按去掉 `cd` 前缀后的主命令聚合，`--all-commands` 列出全部分组；JSON 保留 `by_command` 并新增 `by_primary_command`。`tks gain` 补充 prompt cache 命中率口径说明。

## 2026.12.27.18.42.28

- zstd 请求体改为流式解压并限制输出 32MB，超限返回 `413`；非法 zstd 保持原样透传兼容。
- Codex 订阅凭据注入改为显式 opt-in：新增 `codex_auth` 配置（默认 `false`）与 `--codex-auth` 参数。
- `env --host` 校验 IPv4/IPv6/域名并对导出值做 shell 引号转义。
- 遥测与调试转储目录权限收紧为 `0700`、文件为 `0600`。
- 代理拒绝包含 `..`、编码点段、反斜杠或控制字符的请求路径。
- release 工作流顶层权限降为 `contents: read`，仅 `release` 作业保留 `contents: write`。
- 归档代码扫描报告并记录剩余可接受告警。

## 2026.12.27.11.36.27

- `tks gain --failures` 新增错误回退统计：单独汇总压缩器错误回退（`<compactor>/error`）与原文归档失败回退（`recall_failed`），文本和 JSON 输出均包含总数及按压缩器分组。
- 压缩器匹配或压缩阶段发生 panic 时使用 `catch_unwind` 回退原文，统计中记为 `<compactor>/error`；压缩流程其他位置 panic 时整体回退并记为 `compact/error`。
- 修复 clippy 警告。
- 测试改进：`ExecutableFileBusy` 偶发竞态自动重试；测试临时目录自动清理。

## 2026.12.26.22.08.52

- Prompt cache 历史冻结：只压缩当前轮新到达的工具输出，旧历史工具结果保持原字节透传。
- `tks gain` 从上游 JSON/SSE usage 记录 `prompt_tokens`、`cached_tokens`、`cache_hit_pct` 并显示 `Prompt cache hit`；JSON 汇总包含对应字段。
- 压缩改写采用 16 字符最小收益阈值（不达标记为 `below_threshold`）；新增会话级 prompt cache 熔断，曾命中后连续两次大 prompt 零命中时 600 秒内透传。
- 字节级请求改写失败时保持原始请求体透传，不再回退全量重序列化，避免破坏 prompt cache 前缀。
- 每次被采纳改写的原文归档到本地并记录 `recall_id`；新增 `tks recall <id>` 回取、`tks recall --purge --yes` 清理、14 天过期、条数/体积上限、并发锁与归档失败回退（`recall_error`）。


## 2026.12.26.21.06.23

- `rtk` 前缀命令（含 `cd <dir> &&`、环境变量前缀、路径调用及复合命令任一段）整段透传，避免与 Codex rtk hook 二次压缩；`rtk read` 纳入文件正文保护兜底。
- 支持 `Content-Encoding: zstd` 的请求体解压，Codex 0.180 压缩请求经解码后正常压缩工具输出并写入 `proxy.jsonl`；转发上游时移除 `content-encoding`，解码失败或其它编码保持原样透传。

## 2026.12.26.12.01.09

- 新增 `token-saver gain` 和短别名 `tks`，从 `~/.cache/token-saver/proxy.jsonl` 汇总节省量、命令比例和历史，支持按日/周/月、项目范围、配额估算、分组归因、JSON/CSV 输出与 `--reset` 清空记录。token 数按字节数除以 4 估算。发行包同时附带 `tks` 快捷方式。
- `gain --project` 只统计当前项目目录；没有 `cwd` 的旧记录不会进入项目范围，并会说明原因。
- 新请求会记录 `cwd`，供 `--project` 过滤。
- 压缩工具输出后只替换对应的 `output` / `content` 字段，其余 JSON 字节保持原样。
- 请求体上限改为 `32MB`。
- 级别 3/4 的未匹配清理只作用于 Bash 日志；抽不出命令的 `exec`、普通 MCP 业务结果和文件正文保持透传。
- 补齐 P1 命令压缩，并让 `cargo`、`go`、`gh`、`kubectl`、`docker`、JS 包管理器等带取值全局参数的写法仍能匹配。
- `git show HEAD:path` 这类 blob 内容保持原文；只有 unified diff 才按 diff 规则压缩。
- `playwright` 只匹配 `test`；`curl -S` 仍去掉响应头；`gh` / `glab` 的 `--json` 输出保持透传。
- `git status -sb` / `-bs` 这类短格式保持原文；`pytest -x`、`gradle test -x` 不再被当成诊断开关而整段透传。
- `git status -z`、`-v` / `--verbose` 保持原文；级别 4 也不再截断短格式状态列表。`--ignored` 不再把忽略文件写成未跟踪或未暂存，`--show-stash` 会留下 stash 提示。
- `git diff` / `git show` / `git log` 的 `--numstat`、`--shortstat`、`--summary`、`--raw`、`--dirstat` 以及 `--stat` / `--name-only` / `--name-status` 文件列表保持原文；级别 4 不再截掉中间文件名。`git log --stat` 不再按 unified diff 截断长统计。

## 2026.12.26.00.05.32

面向 Codex CLI 的本地压缩代理。

- 新增 `echo ---` / `echo ===` 分隔的复合命令分段压缩：按分隔线切开输出，对每段分别匹配现有压缩器并原样拼回分隔线；标记缺失/错位或不安全 shell 形式整段透传，单段异常或膨胀回退原文。
- 压缩级别 `0` 到 `4`，默认 `2`。CLI `--level` 覆盖配置文件。
- P0 命令压缩：git、ls、grep/rg、find、tree、Maven/mvnd、Gradle、Cargo、pytest、Go、JS 测试与构建、make、lint、pip/uv 安装，以及 journalctl、systemctl、docker/podman、ps、日志型 tail。
- 识别 Codex `exec_command` 信封和可抽出命令的 MCP 远程 shell。
- `cat` / `sed` / `nl` / `head` 以及源码 `tail` 保持透传。

## 版本号

发行版本号取仓库根目录 `VERSION`，格式为 `YYYY.MM.DD.HH.MM.SS`。

推送该格式的标签后，GitHub Actions 会自动构建并发布 Linux x86_64 和 Windows x86_64 安装包。普通提交到 `main` 只跑测试，不会改 `VERSION`，也不会触发发行构建。

---

返回 [文档索引](README.md) · [项目 README](../README.md)
