# 截断输出原文回取（recall）

## 背景与目标

压缩器截断长输出时会在结果中写 `... omitted N lines ...` 或 `... +N more...`，模型只看到摘要，需要细节时只能重跑命令。原文回取把被截断的原始工具输出保存在本机，并给出可恢复的短 id。

本次目标全部使用确定性规则，不调用大模型、不发网络请求：

1. 每次被采纳的工具输出改写（通过收益阈值）都归档原文，并在 JSONL 记录 `recall_id`，任意压缩结果都可通过 `tks recall <id>` 还原。
2. 当压缩后输出仍带有省略标记且加入提示后仍满足节省阈值时，额外在末尾附加 `[token-saver recall: tks recall <id>]`，让模型直接看到可取回 id。

## 使用场景

- Codex / Anthropic 请求中的长输出被层级 3/4 或命令压缩器截断，模型需要被省略的行。
- 人工排查或审计时按 id 查看当时完整的工具输出。

## 范围

包含：

- id 为原文的 FNV-1a 64 位十六进制（16 字符）；内容相同的输出复用同一 id。
- 默认目录 `~/.cache/token-saver/recall/`，可用 `TOKEN_SAVER_RECALL_DIR` 覆盖；Unix 下目录权限 0700、文件权限 0600。
- 任意被采纳改写都会存档并在 `tool_results[].recall_id` 记录 id；未采纳/透传不存档、无字段。
- 归档写入失败时回退原文（不改写请求字节），`compactor` 记为 `recall_failed`，`recall_error` 记录错误原因，`recall_id` 省略；成功归档时 `recall_error` 省略。
- 仅在输出行匹配 `... omitted <数字> lines` 或 `... +<数字> more`（后缀须有边界）时附加提示；提示本身必须让改写仍满足至少 16 字符收益，否则只存档不附加提示。
- 归档超过 14 天自动过期清理；目录超过 500 条或总大小超过 64MB 时按修改时间清理最旧的，收敛到最多 400 条且不超过 48MB。
- 提供 `tks recall --purge --yes` 显式清空全部归档 `.txt`（保留 `.lock` 与其他文件），输出清理条数和字节数。
- 归档写入串行化：进程内互斥锁 + 目录 `.lock` 文件独占锁（`File::lock`，跨进程生效）；同内容并发写复用同一 id，写失败清理半成品文件。
- CLI：`token-saver recall <id>` / `tks recall <id>`，原样输出原文；非法 id 直接拒绝。

不包含：

- 不调用 LLM 生成摘要，也不回写或修改压缩结果。
- 不做跨机同步、检索或 RTK proxy 的 ICM/CCR 数据库。
- 不在测试环境写入用户缓存目录（测试默认使用临时目录）。

## 优先级

P1（确定性 CCR 回取能力，补齐截断后的原文恢复）。

## 验收标准

- [x] 压缩输出含省略标记且收益仍达标时，附加 `[token-saver recall: tks recall <id>]`。
- [x] 无省略标记或加提示后收益不足 16 字符时不附加提示，但仍归档并记录 `recall_id`。
- [x] 未采纳/透传结果不产生 `recall_id`，JSONL 省略空字段。
- [x] `recall::store` / `load` 同内容复用 id，原文往返一致；非法 id（含路径穿越）被拒绝；超量归档按条数清理。
- [x] CLI `recall <id>` 用临时 HOME 验证从服务写入的存档恢复完整原文。
- [x] 新提示不改变遥测中 `compacted_chars` 与实际转发长度的关系。
- [x] 并发归档同内容只生成一个文件并返回同一 id；并发不同内容全部可读；已存在半写文件时改用下一盐值且不丢原文。
- [x] 严格省略标记只匹配带数字且后缀有边界的真实格式，普通含 `... +` 文本不误加提示。
- [x] 超过 14 天的归档在清理时删除；`recall --purge --yes` 只删 `.txt` 并汇报条数/字节；缺少 `--yes`、带 id 或未知参数报错。
- [x] 归档存储失败时请求体保持原字节，不应用压缩改写；JSONL 记录 `compactor: "recall_failed"` 和 `recall_error`，不记录 `recall_id`（Responses 与 Anthropic 两条路径均覆盖）。
- [x] `cargo test` 全通过（201 + 8 + 18）。

## 当前状态与实现记录

- 状态：已实现，未提交、未发版。
- 实现：`src/recall.rs`（内容 id、本地存储、并发锁、清理、CLI）、`src/main.rs`（`recall` 子命令）、`src/proxy/proxy.rs`（截断提示与存档）、`tests/cli_level.rs`（端到端回取）。
- 无模型调用：仅哈希、文件存取、锁与字符串判断。

---

返回 [文档索引](../README.md)
