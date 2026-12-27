# 压缩器 panic 兜底

## 背景与目标

压缩器内部仍有少量 `unwrap()` 等可能 panic 的路径。此前压缩器只对返回 `Err` 做回退，panic 会直接中断当前请求处理，导致代理无法完成响应转发。目标是在压缩器任一环节 panic 时同样回退原文，不阻断请求。

## 使用场景

- 某个命令压缩器在匹配或压缩阶段触发 panic。
- 复合命令分段压缩中某一压缩器 panic。
- 压缩器之外的复合命令解析、未匹配清理等压缩流程异常 panic。

## 范围

包含：

- 每个压缩器的 `matches` / `compact` 调用使用 `catch_unwind` 隔离，panic 时返回原文，`compactor` 记为 `<compactor>/error`，`changed = false`。
- `Registry::compact` 整体再加一层 `catch_unwind` 兜底，未归因到具体压缩器的 panic 回退原文，`compactor` 记为 `compact/error`。
- panic 回退与普通错误回退口径一致，可被 `tks gain --failures` 的错误回退统计识别。

不包含：

- 不改变压缩器的正常输出与错误返回语义。
- 不捕获进程级 abort 或非 unwinding panic。
- 不修改 panic hook，默认 panic 信息仍输出到 stderr。

## 优先级

P1

## 验收标准

- [x] 压缩器 `compact` panic 时输出原文、`compactor` 为 `<name>/error`、`changed` 为 false。
- [x] 压缩器 `matches` panic 时同样回退原文并标记 `<name>/error`。
- [x] 压缩流程其他位置 panic 时整体回退原文并标记 `compact/error`。
- [x] 既有错误回退与正常压缩行为不变，`cargo test` 全通过。

## 当前状态与实现记录

- 状态：已实现，未发版。
- 实现：`src/compact/registry.rs` 增加 panic 隔离与 `error_fallback` 辅助；`src/compact/tests.rs` 新增 `registry_panicking_compactor_falls_back_to_raw`；更新 `docs/guides/compactors.md`、`docs/guides/logging-debugging.md`。

---

返回 [文档索引](../README.md)
