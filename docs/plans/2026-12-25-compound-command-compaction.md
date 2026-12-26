# 复合命令分段压缩

- **状态**：已实现（2026-12-25，随版本 `2026.12.26.00.05.32` 发布）
- **优先级**：P0 补齐
- **实现位置**：`src/compact/compound.rs`、`src/compact/registry.rs`
- **测试**：`src/compact/compound.rs`、`src/compact/tests.rs`、`src/proxy/tests.rs`

## 背景与目标

Codex CLI 常把多条命令用 `;` / `&&` / `||` / 换行拼成复合命令执行，并常用 `echo ---` / `echo ===` 输出分隔标记。此前只压缩单一生产者命令，带顶层复合分隔符的命令整段透传，长输出（如先 `git status` 再 `ls -la`）无法按命令语义压缩。

目标是在不改写命令、不丢失可辨认段的前提下令复合命令默认纳入压缩，同时用严格切分校验避免误压。

## 使用场景

- 直接 `exec_command`：`git status; echo ---; ls -la`
- `&&` 或换行分隔：`git status && echo === && ls -la`、多行命令
- 带 `cd ... &&` 前缀：`cd /repo && git status; echo ---; ls -la`
- Code mode 单条 `exec` 抽出的复合命令、Codex `Chunk ID` / `Output:` 信封内复合命令
- MCP 远程 shell（`*execute_command`）返回的 `stdout:` / JSON content 复合输出

## 范围

### 包含

- 只处理 `Bash` 工具输出；按顶层 `;` / `&&` / `||` / 换行解析命令段，允许引号内的分隔符不切分
- 仅接受以 `echo ---` 或 `echo ===`（支持引号包裹）作为分隔命令的交替结构：`命令 - 分隔标记 - 命令 ...`
- 输出中独立的 `---` / `===` 行作为切分边界，命令行段数与输出片段数、分隔标记顺序必须一一对应
- 每段沿用现有压缩器优先级和当前压缩级别；分隔线原样拼回；`compactor` 字段记为 `compound`
- `cd <dir> &&` 前缀并入后续命令；环境变量赋值沿用现有命令匹配逻辑（`rtk` 前缀自 2026-12-26 起改为整段透传，见 [rtk 命令透传](2026-12-26-rtk-command-passthrough.md)）
- `cat` / `sed` / `nl` / `head` 等文件读取段保持原文；单段压缩器报错或结果膨胀时该段回退原文；最终结果不会比原文更长

### 不包含

- 没有 `echo ---` / `echo ===` 分隔标记的复合命令：无法可靠切分输出，保持透传（级别 3/4 仍按未匹配输出规则清理）
- 命令替换 `$()` / 反引号、子 shell `()`、花括号组、heredoc、后台 `&`、续行等不安全或无法可靠判定边界的 shell 形式：整段透传
- 不改变命令执行内容，不压缩普通 MCP 业务结果、网页搜索结果和文件正文
- 分离标记仅支持 `---` 和 `===`，其它 `echo` 文本不视为分隔符

## 验收标准

- [x] 单段/多段 `echo ---` / `echo ===` 分隔复合命令按命令段分别命中压缩器，分隔线原样保留，结果短于原文
- [x] 无分隔标记、标记缺失/多余、段数与标记顺序不匹配时整段透传
- [x] 带引号的标记和 `cd ... && cd ... &&` 前缀能正确解析
- [x] 命令替换、子 shell、花括号、heredoc、后台符、未闭合引号等保守回退
- [x] Code mode、Codex 信封、MCP 远程 shell 输出中的复合命令均能压缩并保持外层格式
- [x] 文件读取段保持原文；段压缩器报错或结果更长时仅回退该段且整体不膨胀
- [x] `level: 0` 直接透传；`level: 2` 默认生效；`level: 4` 未匹配段仍按通用规则截断

## 当前状态与实现记录

- 2026-12-25：新增 `src/compact/compound.rs` 完成命令分段解析与输出切分，`src/compact/registry.rs` 接入 `compound` 压缩流程
- 2026-12-25：补充单元测试与端到端请求测试，覆盖见 `src/compact/tests.rs`、`src/compact/compound.rs`、`src/proxy/tests.rs`
- 文档：`docs/guides/compactors.md` 说明复合命令分段压缩；`docs/requirements-command-coverage.md` 标记该项已实现并更新透传约束

---

返回 [文档索引](../README.md) · [项目 README](../../README.md)
