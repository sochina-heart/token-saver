# 使用示例

## 启动、健康检查并执行 Codex 任务

```bash
# 终端 1：启动本地代理
./target/release/token-saver --port 8081

# 终端 2：确认端口可访问
curl -s http://127.0.0.1:8081/health
# {"status":"ok","service":"token-saver","version":"2026.12.31.14.17.31","upstream":"","level":2}

# 把 Codex 的请求指向代理
eval "$(./target/release/token-saver env --port 8081)"
echo "$OPENAI_BASE_URL"
# http://127.0.0.1:8081/v1

# 正常使用 Codex
codex "整理这个仓库的目录结构"
```

`env` 会同时导出 `OPENAI_BASE_URL` 和 `ANTHROPIC_BASE_URL`。当前保证的用法是 Codex CLI 走 OpenAI Responses API。

## 查看压缩效果

安装后可以用短别名 `tks`，它和 `token-saver` 是同一个程序：

```bash
tks gain
tks gain --history
tks gain --daily
tks gain --weekly
tks gain --monthly
tks gain --project
tks gain --by-method
tks gain --failures
tks gain --format json
tks gain --format csv
```

常用参数说明（完整列表见 `tks gain --help`）：

| 参数 | 作用 |
|---|---|
| `-p`, `--project` | 只统计当前项目目录及其子目录 |
| `-g`, `--graph` | 追加每日节省量的 ASCII 图 |
| `-H`, `--history` | 显示最近 10 条命令历史 |
| `-q`, `--quota` | 按订阅档位估算月度配额节省 |
| `-t`, `--tier <TIER>` | 配额档位：`pro` / `5x` / `20x`，默认 `20x` |
| `-d` / `-w` / `-m` / `-a` | 按日 / 周 / 月分别展示，或一次展示全部 |
| `-f`, `--format <FORMAT>` | 输出格式：`text` / `json` / `csv`，默认 `text` |
| `-F`, `--failures` | 显示透传（未压缩）及错误回退（`<compactor>/error`、`recall_failed`）的工具结果统计。文本里的 Top Commands 按去掉 `cd` 前缀后的主命令聚合，并给出按字符量排序和透传原因分组；`--all-commands` 列出全部分组 |
| `--all-commands` | 配合 `--failures` 输出完整主命令分组，不再只显示前 10 条 |
| `--by-method` / `--by-rule` / `--by-layer` | 按压缩器名（`compactor`）或工具名（`tool_name`）分组汇总 |
| `--reset` | 清空 `proxy.jsonl` 及轮转归档；非交互环境需同时传 `--yes` |
| `--watch` | 终端里每 2 秒刷新；非终端自动退回静态文本视图 |
| `--text` | 配合 `--watch` 强制静态文本视图 |

`--recalls`、`--by-pipeline`、`--pipeline`、`--shadow` 属于 RTK 专属能力，传入时会明确报错退出。

当轮请求带有工具结果，并且上游发送成功后，代理会向 `~/.cache/token-saver/proxy.jsonl` 追加一行记录。当前文件达到 8MB 时轮转为 `proxy.jsonl.1` 等归档；归档保留 14 天，合计超过 64MB 时删除最旧归档。`tks gain` 会读取当前文件和这些归档。健康检查、没有工具结果的请求不会写入。只有当前轮新到达的工具输出会被压缩，历史轮次已经出现过的工具输出按原字节透传，避免改变前缀字节破坏 prompt cache。`tks gain` 会汇总总节省量和各命令节省比例；token 数按字节数除以 4 估算，百分比是工具输出的字符比例。`tks gain` 还会根据上游响应 usage 展示 `Prompt cache hit`（缓存命中量 / prompt 总量）。这个命中率包含首轮，以及后续轮次里新工具输出带来的增量；`--format json` 的汇总含 `prompt_tokens`、`cached_tokens`、`cache_hit_pct`，以及 `rewritten_requests`、`cache_bypassed_requests`、`below_threshold_requests`、`rewrite_failed_requests`、`history_frozen_requests`。`tks gain --failures --format json` 仍保留原有 `by_command`，并包含 `by_primary_command`、`by_primary_command_chars` 和 `by_reason`。`tks gain --project` 只统计当前目录及其子目录里记下的请求。旧记录如果没有 `cwd`，不会进入项目范围；这时命令会说明这些记录不能计入 `--project`，而不是显示成完全没有日志。

也可以继续用 `jq` 查看单次记录：

```bash
tail -n 1 ~/.cache/token-saver/proxy.jsonl | jq \
  '{path, turn_index, level, cwd, total_original_chars, total_compacted_chars, total_saving_pct, tool: .tool_results[0]}'
```

示例输出：

```json
{
  "path": "/v1/responses",
  "turn_index": 1,
  "level": 2,
  "cwd": "/work/proj",
  "total_original_chars": 277,
  "total_compacted_chars": 102,
  "total_saving_pct": 64,
  "prompt_tokens": 12000,
  "cached_tokens": 9000,
  "cache_hit_pct": 75,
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

`cwd` 为空时，这一字段不会出现在 JSON 行里。调试转储用法见 [日志与调试](logging-debugging.md)。完整 `gain` 参数见 `tks gain --help`。

## 取回被截断的原文

压缩输出里出现 `... omitted ...` 或 `... +N more...` 且仍省至少 16 字符时，末尾会附加 `[token-saver recall: tks recall <id>]`。用短别名取回原文：

```bash
tks recall <id>
```

每次被采纳的压缩改写都会把原文保存在 `~/.cache/token-saver/recall/<id>.txt`，并把 id 写入 JSONL 的 `tool_results[].recall_id`（没有省略标记时不改输出文本）；可用 `TOKEN_SAVER_RECALL_DIR` 覆盖目录。归档超过 14 天会清理；超过 500 条或 64MB 时按修改时间清理最旧的，收敛到最多 400 条且不超过 48MB。需要立即清空时执行：

```bash
tks recall --purge --yes
```

只删除归档 `.txt` 文件并输出清理条数/字节数。

如果归档写入失败（如目录不可写或磁盘已满），代理会放弃本次改写保持原文，JSONL 中该工具结果的 `compactor` 会记为 `recall_failed`，并用 `recall_error` 记录原因，不写 `recall_id`。

## 查看 CLI 帮助

```bash
./target/release/token-saver --help
./target/release/token-saver env --help
./target/release/token-saver gain --help
tks gain --help
./target/release/token-saver recall --help
./target/release/token-saver --version
```

---

返回 [文档索引](../README.md) · [项目 README](../../README.md)
