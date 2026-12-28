# 待生成：透传缺口优化

只列还没写进该仓库测试目录的行为。生成用例阶段不改产品代码、不提前写测试代码。运行：`cargo test --all-targets`。

已有测试不要重写：

- `src/compact/compound.rs` 里原有 `---` / `===` 解析、引号 marker、不安全 shell 回退
- `src/compact/tests.rs` 的 `compound_echo_separated_commands_compact_per_segment`、`compound_keeps_protected_file_read_segment`、`compound_split_failure_passthrough`、`compound_multiple_markers_in_order`
- `src/proxy/tests.rs` 的 `cache_breaker_bypasses_compaction_after_repeated_misses`（熔断时 `tool_results` 仍为空）
- `tests/gain_cli.rs` 的 `gain_attribution_and_failures`、`gain_failures_reports_error_fallbacks`（JSON 仍保留 `by_command`）
- `src/gain.rs` 的 `command_key_normalizes_shell_commands_and_fallbacks`

建议落点：`src/compact/compound.rs`、`src/compact/tests.rs`、`src/proxy/tests.rs`、`src/gain.rs`、`tests/gain_cli.rs`。

- [ ] `git status; echo ===GBK2; ls -la` 能解析，marker 为 `===GBK2`，两段分别压缩，分隔线原样拼回
- [ ] `echo '--- repo status'`、`echo ====`、`echo '=== OPS ==='`、`echo "---FILES---"` 同样切开
- [ ] `echo playwright`、`echo hi`、`echo ===$HOME`、`echo '=== $(ls)'` 不当分隔符，整段透传
- [ ] 带标签 marker 的段数或输出 marker 行数量不一致时整段透传
- [ ] `git status; echo ===GBK2; cat src/main.rs` 压缩 git 段，文件正文保持原文
- [ ] 原有 `git status; echo ---; ls -la` 行为不变
- [ ] 级别 4 下，未匹配单行超过 4000 字节的 Bash 日志被截断，含 `... omitted N chars ...`，结果不长于原文
- [ ] 级别 2 下，同样的单行超长未匹配输出保持透传
- [ ] 级别 4 下，`cat` 文件正文、`rtk` 前缀、`--json` / `--output json`、以 `{` 或 JSON 数组开头的输出不被字符截断
- [ ] 级别 4 下，`[INFO] ...` 这类非 JSON 的超长少行日志仍可按字符截断
- [ ] 截断后的省略标记能触发既有 recall 提示规则
- [ ] 请求改写成功时 JSONL 写入 `rewritten`、`rewrite_saved_chars`、`history_frozen`
- [ ] 节省不足 16 字符时写入 `below_threshold`，且不改请求字节
- [ ] 熔断透传请求写入 `cache_bypassed` 和 `history_frozen`，请求体保持原字节，`tool_results` 仍为空
- [ ] 旧 JSONL 缺少新字段时仍能被 `load_entries` 和 `tks gain` 读取
- [ ] `tks gain --failures` 文本 Top Commands 把 `cd /very/long/path && git status; echo ===X; ls` 聚到 `git status`，不再按 40 字符截断的 `cd` 前缀合并
- [ ] `tks gain --failures --all-commands` 列出全部主命令分组
- [ ] `tks gain --failures --format json` 保留 `by_command`，并包含 `by_primary_command`
- [ ] `tks gain` 文本包含 prompt cache 命中率口径说明
