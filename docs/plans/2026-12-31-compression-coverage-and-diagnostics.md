# 压缩覆盖率与透传归因改进

- **状态**：待实现（2026-12-31 需求整理）
- **优先级**：P0（第 1 项）、P1（第 2–3 项）、P2（第 4 项）、P3（第 5 项）
- **预期实现位置**：`src/compact/registry.rs`、`src/proxy/proxy.rs`、`src/telemetry.rs`、`src/gain.rs`
- **数据依据**：2026-12-28 09:57–12-31 10:46 本机 `proxy.jsonl` 分析（2420 条请求、2977 个工具结果、24 个工作目录）

## 背景与目标

本机累计压缩 6,411,270 → 5,669,002 字符，节省 742,268 字符（按 bytes/4 约 185.6K tokens，11.6%），prompt cache 命中 95.3%、错误回退 0。但覆盖率和归因仍有明显缺口：

- **零节省结果占 78.5%**：`passthrough` 2157 条 + `below_threshold` 181 条，合计 2338/2977，占原始字符 68.8%（4,289,037 字符）。实际被压缩的 639 条平均节省 37.1%。
- **节省高度集中**：`truncate` 542,233 字符（73.1%）、`grep` 87,122（11.7%），两者合计 84.8%；`compound` 284 次仅省 45,840（9.1%）。
- **JSON 分支短路导致彻底透传**：`compact_unmatched`（`src/compact/registry.rs:223`）在 `wants_json_compaction` 为真时直接 `return compact_json_output(...)`；当命令带 `--output json` 但输出不是合法 JSON（典型为上游 Codex `exec_command` 截断到 40215 字符的半截 JSON，或管道/标签混合输出）时，`minify_json` 的 `serde_json::from_str` 失败即返回 `passthrough`，不再回退通用截断。12-28 11:16 的 `"$MULTICA_CLI_PATH" agent list --output json`（40215 字符）当时运行的是尚未实现 JSON 压缩的旧版；升级后 12-29~12-31 命中 `json` 16 次，但 json-flagged 透传仍有 106 条。
- **非 Bash 工具输出完全未覆盖**：480 条 / 347,608 字符，节省 0，占透传字符 8.1%；其中 `dbx_query` 167,310、`dbx_explain_query` 66,271、`dbx_execute_query` 51,870、`dbx_list_connections` 23,250。根因是 `compact_unmatched` 开头 `if tool_name != "Bash" { return passthrough(raw); }`（`src/compact/registry.rs:215`）。
- **透传原因不可归因**：19 条 ≥20K 字符的透传合计 610,140 字符（占透传字符 14.2%），日志只记 `passthrough`，无法区分「主动保护文件正文」「上游已截断」「JSON 解析失败」「不该压的短输出」。文本 `gain --failures` 按 `by_command` 聚合，`cd /home/ko/multica_wor…` 以 1153 次居首，掩盖了命令细节与字符量大头。

目标：在不破坏文件正文保护、prompt cache 命中率与压缩确定性的前提下，提升透传覆盖率，并让剩余透传可归因、可量化。

## 使用场景

- Codex 执行 `--output json` 命令，但输出超过上游 `exec_command` 上限（日志中多次出现恰好 40215 字符）或输出经管道/标签混合后不是完整 JSON，期望仍能安全截断并用 `recall` 回取原文。
- 通过 dbx MCP 查询数据库，返回大段表格/JSON 结果，期望对低信息密度部分做无损或安全压缩。
- 排查「为什么这条大输出没被压缩」时，能从 `proxy.jsonl` 与 `tks gain --failures` 定位具体原因，而不是只有 `passthrough` 一个标签。
- 长期运行代理时，`proxy.jsonl` 不轮转（3.5 天已 2.5MB），期望与 recall 归档一致的保留策略。

## 范围

### 包含

1. **JSON 压缩失败后回退通用截断（P0）**
   - `wants_json_compaction` 命中但 `compact_json_output` 未产生收益时，不再 `return` 短路，继续走 `normalize` 与 `truncate_unmatched` / `truncate_unmatched_chars`。
   - 合法 JSON 的 minify 与可解析数组截断行为不变；回退后的截断仍带可见省略标记与 `recall_id` 回取，归档失败回退原文并记 `recall_error`。
2. **非 Bash MCP 工具结果压缩（P1，先评估再实施）**
   - 针对明确安全的只读查询类工具（优先 dbx 系列：`dbx_query`、`dbx_explain_query`、`dbx_execute_query`、`dbx_list_connections`）评估结构化输出压缩，例如去冗余空白、重复表头、超长行裁剪。
   - 具体保留字段与裁剪阈值需先抽样确认不影响 agent 后续引用，再写实现。
3. **透传归因与统计可读性（P1）**
   - 为透传补充原因标记（如 `json/invalid`、`protected_file_body`、`upstream_truncated`），或新增独立字段写入 JSONL；不得与错误回退约定（`<compactor>/error`、`recall_failed`）冲突，旧日志读取和 `gain --failures` 的 `passthrough` 总数统计保持兼容。
   - `gain --failures` 文本 Top Commands 默认按主命令聚合（已有 `by_primary_command` 逻辑可复用），并补充按字符量的排序视图，避免大输出被高频短命令淹没。
4. **无分隔符复合命令白名单（P2）**
   - 沿用 [压缩率与缓存命中率扩展优化](2026-12-29-compression-cache-hit-expansion.md) 已列的 P2 项：`cmd1; cmd2; cmd3` 仅对不含文件正文读取且可压缩段占主导的形式评估白名单切分（约 160K 字符口径），需单独确认后实施。
5. **JSONL 日志轮转/归档（P3）**
   - 与 recall 归档（14 天 / 500 条 / 64MB）对齐，提供日志轮转或定期归档策略，避免单文件无限增长；`tks gain` 对多文件读取保持兼容。

### 不包含

- **不压缩文件读取正文**：`cat` / `sed` / `nl` / `head` / 源码 `tail` 继续由 `protects_file_body` 保护（`src/compact/level.rs:311`），不放开、不扩大范围。
- **不压缩非查询类工具结果**：`apply_patch`、`Read` 及写入/编辑类 MCP 工具结果保持原文。
- **不改变缓存与冻结策略**：历史冻结、改写阈值、会话熔断、prompt cache key 与压缩确定性不变；不在会话内切换 `level` 或改配置。
- **不改变命令执行内容**，不新增对上游截断行为的假设（40215 字符只作为现场观测事实，不作为硬编码常量）。

## 优先级

| 优先级 | 项 | 依据 |
|---|---|---|
| P0 | 1. JSON 失败回退通用截断 | 逻辑缺陷明确，改动集中在 `registry.rs`，直接覆盖 106 条 json-flagged 透传与上游截断大输出 |
| P1 | 2. 非 Bash MCP 工具结果压缩 | 347,608 字符 / 0 节省，收益明确但需先确认语义安全边界 |
| P1 | 3. 透传归因与统计可读性 | 支撑后续优化决策，兼容现有日志与统计 |
| P2 | 4. 无分隔符复合命令白名单 | 既有计划已列，约 160K 字符口径，需单独确认 |
| P3 | 5. 日志轮转/归档 | 运维健壮性，不影响压缩效果 |

## 验收标准

- [ ] `wants_json_compaction` 命中但 JSON 解析失败时，level 4 下继续走通用截断，输出带可见省略标记与 `recall_id`，且不长于原文；`tks recall <id>` 可取回原文
- [ ] 合法 JSON 的 `json` compactor 行为不变（minify、可解析数组截断、输出校验），相关回归测试通过
- [ ] 上游截断的 40215 字符 JSON 输出在隔离实测中不再整块 `passthrough`
- [ ] 非 Bash 只读查询类工具（按确认后的清单）产生可量化节省，且不破坏结果表格/字段语义；未纳入清单的工具保持原文
- [ ] 透传原因标记写入 JSONL，旧日志可正常读取；`gain --failures` 的 `total` / `passthrough` 统计与错误回退统计兼容
- [ ] `gain --failures` 文本按主命令聚合，并能按字符量排序查看透传大头
- [ ] 真实日志回归：整体压缩率、透传率、prompt cache 命中率与改动前基线对比，无缓存命中回退
- [ ] 日志轮转/归档后 `tks gain` 能跨文件正确汇总（如实施第 5 项）

## 当前状态与实现记录

- 2026-12-31：整理需求，未实现。数据来自本机 `proxy.jsonl`（2420 条请求，2026-12-28 至 12-31）与 `src/compact/registry.rs`、`src/gain.rs` 静态核对；40215 字符现象已单独排查，见本文件背景与 [压缩率与缓存命中率扩展优化](2026-12-29-compression-cache-hit-expansion.md)。

---

返回 [文档索引](../README.md) · [项目 README](../../README.md)
