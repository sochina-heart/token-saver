# Prompt cache 改写阈值与会话熔断

## 背景与目标

即使只压缩当前轮工具输出，过小的压缩收益也可能不值得改动请求字节；如果某会话明确出现过 prompt cache 命中、之后在持续压缩时反复出现大 prompt 零命中，继续压缩可能持续放大成本。

本次目标全部使用确定性规则，不调用任何大模型：

1. 压缩收益不足阈值时放弃改写，保持原文透传。
2. 按会话记录 prompt cache 命中情况，命中异常时临时熔断压缩并回退透传。

## 使用场景

- Codex / Anthropic 经 token-saver 转发，工具输出压缩收益很小（少于 16 字符）。
- 长时间会话先有缓存命中，随后在发生压缩的请求上连续出现 prompt token 较大但 cached token 为 0。

## 范围

包含：

- 最小改写收益 `MIN_SAVED_CHARS = 16` 字符；不达标时不改请求字节，统计中 `compactor` 记为 `below_threshold`。
- 会话键优先取请求中的 `prompt_cache_key` / `session_id` / `conversation_id`；缺少显式键时使用 `cwd` 加首条 user 消息指纹，避免同目录多会话共享熔断状态。都为空时用 `default`。
- 熔断条件：该会话曾出现 `cached_tokens > 0`；后续压缩请求（本轮确实减少了字符）满足 `prompt_tokens >= 1000` 且 `cached_tokens == 0` 连续 2 次。
- 熔断后该会话 600 秒内跳过压缩，原始请求体透传；命中恢复或未压缩请求不计入零命中连击。

不包含：

- 不调用 LLM 做摘要、改写判断或压缩。
- 不修改上游响应内容，不调整 provider 的缓存设置。
- 不持久化熔断状态（进程重启后清空）。

## 优先级

P1（prompt cache 保护的第二层）。

## 验收标准

- [x] 压缩节省少于 16 字符时不改写请求，`compactor` 记为 `below_threshold`。
- [x] 未出现过缓存命中的会话不会误触发熔断。
- [x] 先有命中后连续 2 次压缩请求大 prompt 零命中时，会话 600 秒内压缩被跳过，之后自动恢复。
- [x] 缓存命中、小 prompt 或未压缩请求不会推进熔断计数。
- [x] 会话键按 `prompt_cache_key` / `session_id` / `conversation_id` / `cwd` / `default` 优先级生成。
- [x] `cargo test` 全通过（180 + 8 + 18）。

## 当前状态与实现记录

- 状态：已实现，未发版。
- 实现：`src/proxy/cache_guard.rs`（会话熔断状态机）、`src/proxy/proxy.rs`（阈值门与会话接入）、`src/proxy/tests.rs`（阈值、会话键、熔断回退测试）。
- 无模型调用：所有判断均为字符数、token 计数和会话内状态。

---

返回 [文档索引](../README.md)
