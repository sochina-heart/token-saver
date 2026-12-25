# 使用示例

## 启动、健康检查并执行 Codex 任务

```bash
# 终端 1：启动本地代理
./target/release/token-saver --port 8081

# 终端 2：确认端口可访问
curl -s http://127.0.0.1:8081/health
# {"status":"ok","service":"token-saver","version":"2026.12.26.00.05.32","upstream":"","level":2}

# 把 Codex 的请求指向代理
eval "$(./target/release/token-saver env --port 8081)"
echo "$OPENAI_BASE_URL"
# http://127.0.0.1:8081/v1

# 正常使用 Codex
codex "整理这个仓库的目录结构"
```

## 查看压缩效果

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

调试转储用法见 [日志与调试](logging-debugging.md)。

## 查看 CLI 帮助

```bash
./target/release/token-saver --help
./target/release/token-saver env --help
./target/release/token-saver --version
```

---

返回 [文档索引](../README.md) · [项目 README](../../README.md)
