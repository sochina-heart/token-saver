# 日志与调试

- JSONL 记录：默认写入 `~/.cache/token-saver/proxy.jsonl`（Unix 目录 0700、文件 0600）。当轮请求处理了至少一条工具结果，或者该会话正处于 prompt cache 熔断透传，并且上游发送成功后才会追加。健康检查、没有工具结果且未熔断的请求不会写入。当前文件达到 8MB 时轮转为 `proxy.jsonl.1`、`proxy.jsonl.2` 等；归档按修改时间保留 14 天，当前文件与归档合计超过 64MB 时删除最旧归档。日志不按条数裁剪。
- 记录内容：每行保存请求元数据和工具摘要，不保存原始或压缩后的工具正文。有 `cwd` 时会写入该字段；`turn_index` 为 0、空的 `file_path`、缺失的 `read_range` 会省略。透传结果会写入 `passthrough_reason`（如 `protected_file_body`、`json/invalid`、`non_bash`、`unmatched_short`）；旧日志缺这个字段时仍可读取。响应流结束后还会从上游 usage 写入 `prompt_tokens`、`cached_tokens`、`cache_hit_pct`（无 usage 或旧记录时省略）。本轮若改写了请求，会写入 `rewritten` 和 `rewrite_saved_chars`；历史冻结、熔断透传、低于改写阈值、改写失败分别记为 `history_frozen`、`cache_bypassed`、`below_threshold`、`rewrite_failed`。这些新字段在旧日志里缺省为未设置。
- 节省统计：`token-saver gain` 或短别名 `tks gain`。`tks gain --project` 只统计当前项目目录；没有 `cwd` 的旧记录不会算进去。token 数按字节数除以 4 估算。`tks gain --failures` 展示透传与错误回退（`<compactor>/error`、`recall_failed`）统计，文本 Top Commands 按去掉 `cd` 前缀后的主命令聚合，并补充按原始字符量排序和按 `passthrough_reason` 分组。`compactor` 仍记为 `passthrough`，透传总数口径不变。`tks gain` 会汇总当前文件和轮转归档。`tks gain --reset` 会清空当前 JSONL 和全部归档；非交互环境需加 `--yes`。
- 健康检查：`GET /health`。
- 调试转储：使用 `--dump-compacted <dir>` 或配置 `dump_dir` 后（Unix 目录 0700、文件 0600），当轮每次工具调用会生成：
  - `<name>.orig.txt`
  - `<name>.comp.txt`
  - `<name>.meta.json`

历史轮次里已经出现过的工具结果不会重新压缩、不会重新记日志，也不会重新转储。若某会话先前有 prompt cache 命中、随后在压缩请求上连续两次大 prompt 零命中，该会话 600 秒内会跳过压缩并原样透传；状态在内存中，重启清空。会话键优先使用 `prompt_cache_key` / `session_id` / `conversation_id`；缺少显式键时，用 `cwd` 加上首条 user 消息指纹区分同目录的不同会话。`tks gain` 会汇总改写、熔断、低于阈值、改写失败和历史冻结次数。

每次被采纳的压缩改写都会把原文写入 `~/.cache/token-saver/recall/` 并在 `tool_results[].recall_id` 记录 id（`TOKEN_SAVER_RECALL_DIR` 可覆盖，Unix 文件 0600、目录 0700；14 天过期，超过 500 条或 64MB 时清理最旧到 400 条 / 48MB 内；`tks recall --purge --yes` 可立即清空）。截断输出带有省略标记且仍满足节省阈值时，还会在末尾追加 `[token-saver recall: tks recall <id>]`，该提示计入 `compacted_chars`。归档失败时不改写请求，`compactor` 记为 `recall_failed` 并写 `recall_error`（此时无 `recall_id`）。

## 固定上游并开启调试转储

```bash
./target/release/token-saver \
  --port 8081 \
  --upstream https://api.openai.com \
  --verbose \
  --dump-compacted /tmp/token-saver-dump
```

运行一次 Codex 任务后，`/tmp/token-saver-dump` 中会生成当轮每次工具调用的三份文件：

```bash
ls /tmp/token-saver-dump
# 20261225T150000-000-Bash-call_demo.orig.txt
# 20261225T150000-000-Bash-call_demo.comp.txt
# 20261225T150000-000-Bash-call_demo.meta.json

# 对比压缩前后内容
diff -u /tmp/token-saver-dump/*.orig.txt /tmp/token-saver-dump/*.comp.txt
```

---

返回 [文档索引](../README.md) · [项目 README](../../README.md)
