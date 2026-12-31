# 透传缺口优化

- **状态**：已实现（2026-12-28；第 2 项按默认排除 JSON / 机器可读输出）
- **优先级**：P1（第 1 项）、P2（第 2–4 项）
- **实现位置**：`src/compact/compound.rs`、`src/compact/level.rs`、`src/compact/registry.rs`、`src/compact/compact_more.rs`、`src/telemetry.rs`、`src/proxy/proxy.rs`、`src/gain.rs`
- **数据依据**：2026-12-28 09:57–13:45 另一公司机器的 `proxy.jsonl` 分析（446 条请求、728 个工具结果、565 条透传）。sochina 本机日志不含该时间窗

## 背景与目标

该样本机器累计压缩 86.9K tokens（10.3%），但 565 条透传（合计约 2.58M 原始字符）里存在明显可优化缺口：

- **带分隔符的复合命令未切开**：326 条（约 1.67M 字符，占透传字符约 65%）。`echo_marker` 只认 `---` 和 `===` 两个字面量，实际大量命令使用带标签的变体：`echo ===GBK2`、`echo '=== borrowAudit'`、`echo '--- repo status'`、`echo ====`、`echo '=== OPS ==='`、`echo '=== updateBatchIds ==='`。其中 277 条（约 1.27M 字符）包含 `grep` / `rg` / `ls` / `git` / `find` 等已有压缩器的段。
- **连带保护放大**：`protects_file_body` 发现复合命令里任一段是 `cat` / `sed` / `nl` / `head` 读文件就整段透传，导致同一条命令里的 `grep` / `rg` 段也被一起放弃压缩。
- **严格标记但结构不交替**：14 条（约 29K 字符），如 `cmd; echo ---; cmd2; cmd3`，因包含尾部连续命令段不满足交替结构检查而整段透传。
- **单行/少行超长输出不截断**：`truncate_unmatched` 只按行数触发（level 4 需超过 40 行），`issue comment list --compact --output json` 这类 4–12K 字符的单行输出完全绕过清理。
- **缓存 miss 无法归因**：prompt cache 命中 82.3%（37.7M / 45.8M），剔除早期轮次后不变；日志未记录本轮是否改写、历史冻结与熔断状态，无法拆解 8.2M miss tokens 是正常增量还是代理改写导致。
- **统计可读性**：`gain --failures` 的 Top Commands 只取前 10，且按 45 字符截断分组（`cd /home/ko/multica_workspaces/sirius-q…` 140 条把不同命令并在一起）。

目标：优先减少低风险可压缩透传（重点为带标签分隔符复合命令），再补齐单行长输出、缓存 miss 归因与统计展示。

## 使用场景

- Codex CLI 用 `echo '=== 段名 ==='` / `echo ===GBK2` / `echo ====` 等带标签分隔符执行多条命令，期望按段压缩可压缩段、保留文件正文与分隔线。
- `grep` / `rg` / `ls` / `git` 等与文件读取命令混在复合命令中，期望可压缩段仍被压缩。
- 业务 CLI 单行 JSON 输出（如 `issue comment list --compact --output json`）超长时按需截断并可用 `recall` 回取。
- 排查 prompt cache 命中率下降时，能从日志区分改写、冻结、熔断与正常增量带来的 miss。
- 用户查看 `tks gain --failures` 时需要按主命令（去掉 `cd` 前缀）聚合或获取完整分组清单。

## 范围

### 包含

1. **带标签/变体分隔符的复合命令切分**
   - `echo_marker` 放宽为接受 `echo` 后的单个安全字面量：如 `---`、`===`、`====`、`===GBK2`、`--- repo status`、`=== OPS ===`（可带引号）。
   - 不安全形式（变量、命令替换 `$()` / 反引号、转义、未闭合引号等）不视为分隔符，维持整段透传。
   - 输出按 marker 字面量行顺序一一匹配切分；段数或顺序不匹配仍整段透传。
   - 切分后各段沿用现有 `compound` 行为：文件读取段保持原文，可压缩段按压缩器压缩，分隔线原样拼回。
2. **超长单行/少行未匹配 Bash 输出截断（P2）**
   - 对未匹配压缩器、未受文件正文保护的 Bash 输出，在现有行数截断之外补充字符阈值截断（保留 head/tail + 可见省略标记 + `recall_id` 回取）。
   - `--json` / `--output json` 以及看起来像 JSON 的输出保持透传，不做通用 JSON 压缩或截断。
3. **缓存 miss 归因遥测（P2）**
   - `Entry` 增加本轮改写字节数/是否改写、历史冻结是否生效、cache guard/熔断状态等字段。
   - 只增加日志与统计字段，不改变缓存冻结、改写阈值与会话熔断策略。
4. **统计口径改进（P2）**
   - 透传统计支持按主命令聚合（去掉 `cd` 前缀）或输出完整分组清单；`--format json` 现有字段保持兼容。
   - 补充 prompt cache 命中率口径说明（含首轮与新工具输出增量）。

### 不包含

- 不压缩文件读取正文（`cat` / `sed` / `nl` / `head` / 源码 `tail`）、`apply_patch`、普通 MCP 业务结果与网页搜索。
- 不做无分隔符复合命令的任意切分（`cmd1; cmd2; cmd3` 仍整段透传；级别 3/4 按未匹配规则清理）。
- 不改变命令执行内容、历史冻结策略、改写阈值与会话熔断策略。
- 第 2 项未确认前不默认压缩/截断普通 JSON 业务结果。
- 严格 `---` / `===` 的尾部连续命令段（14 条 / 29K 字符）列为可选扩展，收益较小，不阻塞第 1 项。2026-12-29 已按标记分组实现，见 [带标记复合命令的连续命令段](2026-12-29-compound-trailing-commands.md)。

## 验收标准

- [x] `echo ===GBK2`、`echo '--- repo status'`、`echo ====`、`echo '=== OPS ==='` 等带标签 marker 的复合命令能切开，可压缩段命中压缩器，文件读取段保持原文，分隔线原样拼回
- [x] 含变量/命令替换/转义/未闭合引号的 marker 不切分，整段透传
- [x] marker 段数或输出中 marker 行数量不一致时整段透传
- [x] 原有 `---` / `===` 复合命令行为不变，相关回归测试通过
- [ ] 真实日志回归：透传样本中带标签 marker 命令按主命令命中的 `grep` / `rg` / `ls` / `git` 段产生压缩，结果不长于原文
- [x] 超长单行未匹配 Bash 输出被截断且带省略标记与 `recall_id`；受保护文件正文、`rtk`、机器可读格式不受影响
- [x] 新增遥测字段写入 JSONL 且旧日志读取兼容
- [x] 统计按主命令聚合结果与日志明细一致，JSON 字段兼容

## 当前状态与实现记录

- 2026-12-28：整理需求，未实现。数据来自另一公司机器当日 `proxy.jsonl` 分析；第 2–4 项待确认范围后实施。sochina 本机日志不能用来复核该样本。
- 2026-12-28：按默认范围实现。带标签 marker 按 `---` / `===` 前缀加安全字面量切分；级别 4 对未匹配少行超长 Bash 输出按字符截断，JSON / `--output json` 透传；JSONL 增加改写、冻结、熔断、阈值字段，熔断请求也会落盘；`gain --failures` 文本按主命令聚合，JSON 保留 `by_command` 并新增 `by_primary_command`。对应测试已写入 `src/compact/tests.rs`、`src/compact/compound.rs`、`src/proxy/tests.rs`、`src/telemetry.rs`、`src/gain.rs` 和 `tests/gain_cli.rs`。
- 2026-12-29：补充分析见 [压缩率与缓存命中率扩展优化](2026-12-29-compression-cache-hit-expansion.md)（JSON 无损压缩、命令匹配归一化、缓存命中稳定性）。
- 2026-12-29：带标记但含连续命令的形式改为按标记分组切开，见 [带标记复合命令的连续命令段](2026-12-29-compound-trailing-commands.md)。

---

返回 [文档索引](../README.md) · [项目 README](../../README.md)
