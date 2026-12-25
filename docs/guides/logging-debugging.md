# 日志与调试

- JSONL 记录：默认写入 `~/.cache/token-saver/proxy.jsonl`。
- 健康检查：`GET /health`。
- 调试转储：使用 `--dump-compacted <dir>` 后，每次工具调用会生成：
  - `<name>.orig.txt`
  - `<name>.comp.txt`
  - `<name>.meta.json`

## 固定上游并开启调试转储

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

---

返回 [文档索引](../README.md) · [项目 README](../../README.md)
