# Prompt cache 历史冻结与命中率指标

## 背景与目标

token-saver 在代理层改写请求历史里的工具输出。上游 prompt cache 按请求字节前缀精确匹配命中，如果每轮都重新压缩历史消息，任何压缩结果变化都会让改写点之后的前缀失效，节省的输入 token 可能被 cache miss 重算抵消。

本次目标：

1. 历史工具输出一经发出不再重新压缩，只压缩当前轮新到达的工具输出，保证旧前缀字节稳定。
2. 从上游响应 usage 中记录 prompt 总量与缓存命中量，让 `tks gain` 能看到缓存命中率，避免只看压缩字符数判断收益。

## 使用场景

- Codex Responses API（`/v1/responses`）多轮工具调用经 token-saver 转发。
- Anthropic Messages（`/v1/messages`）历史消息中的 `tool_result` 经 token-saver 转发。
- 使用 `tks gain` / `tks gain --format json` 核对节省量与 prompt cache 命中率。

## 范围

包含：

- 仅处理当前轮的新工具输出：Anthropic 只处理最后一条含 `tool_result` 的 user 消息；Responses 只处理末尾工具输出且位于最后一个工具调用之后的项。其他历史项保持原文并透传。
- 响应为 JSON 或 SSE 时，从 `usage` / `response.usage` / `message.usage` 提取 prompt 总量与缓存读取量；Anthropic 的 `input_tokens + cache_read_input_tokens + cache_creation_input_tokens` 归一为 prompt 总量。
- JSONL 新增可选字段 `prompt_tokens`、`cached_tokens`、`cache_hit_pct`；旧记录保持兼容。
- `tks gain` 文本和 JSON 输出展示缓存命中率。

不包含：

- 不改写 Anthropic `cache_control` / breakpoint。
- 命中率异常自动熔断与回退见 [阈值与会话熔断](2026-12-26-prompt-cache-threshold-and-breaker.md)。
- 不改变压缩级别对当前轮压缩结果的影响；级别切换只影响之后的新请求，不改写历史字节。

## 优先级

P1（直接关系到代理压缩是否净赚）。

## 验收标准

- [x] Anthropic 多轮历史中，只有最后一条 user 消息里的 `tool_result` 被压缩，旧消息字节不变。
- [x] Responses 多轮历史中，只有最后一个工具调用之后的末尾输出被压缩，旧历史输出保持原文。
- [x] Responses 末尾是普通 user 消息时不压缩历史输出，请求体按原字节透传。
- [x] 上游返回 JSON 或 SSE usage 时，JSONL 记录 `prompt_tokens`、`cached_tokens`、`cache_hit_pct`。
- [x] `tks gain` 文本输出显示 `Prompt cache hit`，JSON 汇总包含对应字段；旧记录无该字段时兼容。
- [x] `cargo test` 全通过（174 + 8 + 18）。

## 当前状态与实现记录

- 状态：已实现，未发版。
- 实现：`src/proxy/proxy.rs`（历史冻结与响应 usage 提取接入）、`src/proxy/cache_usage.rs`（usage 提取与 SSE/JSON 解析）、`src/telemetry.rs`（Entry 字段）、`src/gain.rs`（命中率展示）、`src/proxy/tests.rs`（回归测试）。
- 相关背景：token-saver 正常路径已使用字节级替换；本次同时完成历史冻结与命中率指标，并保持 `rewrite_tool_outputs` 失败时原样透传。

---

返回 [文档索引](../README.md)
