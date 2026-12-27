# gain --failures 错误回退统计

## 背景与目标

`tks gain --failures` 之前只统计 `compactor == "passthrough"` 的透传结果，压缩器报错回退（`<compactor>/error`）和原文归档失败回退（`recall_failed`）虽然会让本轮压缩失效并保持原文，却不会出现在失败统计里。目标是在不破坏原有透传统计字段的前提下，单独汇总这两类错误回退。

## 使用场景

- 某个压缩器内部返回错误，代理按 `<compactor>/error` 记录并透传原文。
- 原文归档写入失败（目录不可写、磁盘满等），代理记录 `recall_failed` 并放弃改写。
- 用户执行 `tks gain --failures` 或 `tks gain --failures --format json` 排查压缩失效原因。

## 范围

包含：

- 识别错误回退：`compactor` 以 `/error` 结尾，或等于 `recall_failed`。
- 文本输出新增 "Error Fallback Tool Results" 段：总数、按 compactor 频次统计、最近 10 条命令及 compactor。
- JSON 输出保留原有 `total` / `by_command`（透传），新增 `error_fallback_total` / `error_fallback_by_compactor`。
- 只有透传或只有错误回退时，文本输出仍分别展示对应段落。

不包含：

- 不改变透传统计的口径和原有字段。
- 不解析 `recall_error` 具体原因，也不回放原始/压缩正文。

## 优先级

P2

## 验收标准

- [x] `compactor` 为 `<name>/error` 或 `recall_failed` 的结果计入错误回退统计，不计入透传总数。
- [x] 文本输出展示错误回退总数、按 compactor 分组和最近记录。
- [x] JSON 输出保留 `total` / `by_command`，并新增 `error_fallback_total` / `error_fallback_by_compactor`。
- [x] `cargo test` 相关测试通过。

## 当前状态与实现记录

- 状态：已实现，未发版。
- 实现：`src/gain.rs` 的 `is_error_fallback` 与 `render_failures`，新增单元测试；更新 `docs/guides/usage.md`。

---

返回 [文档索引](../README.md)
