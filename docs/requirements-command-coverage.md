# Codex 命令覆盖需求

本文只保留尚未完成的需求。P0 压缩器、前置匹配、压缩级别和 `echo ---` / `echo ===` 分隔的复合命令分段压缩已经实现。

## 1. 范围约束

- 不改写 Codex 将要执行的命令。
- 不实现 RTK proxy 的 CCR、原文回取、通用 pipeline。
- 不压缩 `cat` / `sed` / `nl` / `head` 读到的文件正文。源码文件的 `tail` 同样透传；日志文件的 `tail` 按已实现的日志规则处理。
- 不压缩 `apply_patch`、普通 MCP 业务结果、网页搜索结果；不做通用 JSON 压缩。
- 不把 RTK 的 90 多条 rewrite 规则一次性搬完。长尾命令按生态分批。
- 不在本文范围内改 Claude Code 协议路径。当前交付只保证 Codex CLI。

## 2. 待实现命令清单

### 2.1 P1：第一期之后

- GitHub / GitLab：`gh pr view`、`gh pr checks`、`gh run list`、`gh issue view`、`glab mr`、`glab ci`
- 端到端测试：`playwright test`
- .NET：`dotnet build`、`dotnet test`、`dotnet restore`
- 其它测试：`ctest`、`phpunit`、`pest`、`rspec`、`python -m unittest`、`tox`
- Python 包装：`poetry install`、`poetry run pytest`
- 集群：`kubectl get pods`、`kubectl logs`
- 包清单：`pnpm list`、`pnpm outdated`、`cargo tree` 的过长输出
- 系统清单：`df`、`du` 的过长输出
- 网络响应：`curl`、`wget` 去掉响应头，正文保留；模型明显在看响应头时透传
- 文本对比与检索：普通 `diff`、`ast-grep`、`wc`
- 原生构建：`cmake --build`、`ninja`
- 格式与迁移：`prettier`、`prisma`
- Windows：`tasklist`
- `sbt`、`mix compile`

### 2.2 P2：有明确项目需求再做

RTK 还覆盖 `aws`、`gcloud`、`terraform`、`helm`、`ansible-playbook`、`dotnet` 以外的多种语言工具、`brew`、`nix search` 等。这些输出形态分散，误压缩代价高。没有对应项目的真实长日志之前，保持透传。

### 2.3 明确保持透传

| 类型 | 例子 | 原因 |
|------|------|------|
| 读文件正文 | `cat`、`sed -n`、`nl`、按范围 `head`/`tail` 源码或配置 | 后续修改依赖原文 |
| 补丁 | `apply_patch` | 不是命令日志 |
| 普通 MCP 业务结果 | 记忆检索、文件列表、能力查询 | 不是 shell 日志 |
| 网页搜索 | `web.run` 一类结果 | 不做网页压缩 |
| 机器可读短格式 | `git status --porcelain`、`pytest --collect-only -q` 若输出已短 | 再压收益低，且容易破坏可解析性 |
| 诊断开关 | `mvn -X`、`cargo build -vv`、`pytest -vv` | 用户或模型在要完整诊断 |
| 没有 `echo ---` / `echo ===` 分隔标记的复合命令 | `cmd1; cmd2; cmd3` | 无法可靠切分输出，误匹配会丢内容 |
| 抽不出命令的 MCP 远程调用 | 参数里没有远端 shell 命令 | 无法选择压缩器 |

## 3. 压缩行为的共同规则

后续新增压缩器仍需遵守：

1. 先去掉 ANSI 和进度条回车刷新，再按命令语义过滤。
2. 失败优先：error、failed、FAILURE、assertion、panic、文件:行号必须留下。
3. 成功噪音可删：Downloading、Progress、Compiling 通过项、通过的测试名。
4. 结论行必须留下：`BUILD SUCCESS`、`BUILD FAILURE`、`test result:`、pytest 最后统计行。
5. 截断必须可见：写明省略了多少行、多少个失败类或多少个单元。
6. 输出已经足够短时原样返回。
7. 压缩器报错、或结果比原文更长时，返回原文。
8. Codex `Chunk ID` / `Output:` 信封只压缩正文，信封头原样拼回。
9. 统计继续写入现有 JSONL；`compactor` 字段使用稳定名字。

## 4. 后续实施顺序

- 按项目需要做 P1、P2。

## 5. 参考

- token-saver 当前压缩器：`src/compact/registry.rs`
- 命令匹配：`src/compact/match_cmd.rs`
- Codex 工具归一化：`src/proxy/proxy.rs` 中的 `normalize_responses_tool_use`
- 复合命令分段压缩需求与实现记录：[docs/plans/2026-12-25-compound-command-compaction.md](plans/2026-12-25-compound-command-compaction.md)
- RTK 命令覆盖说明：本机 RTK 源码树中的 `docs/guide/resources/what-rtk-covers.md`

---

返回 [文档索引](README.md) · [项目 README](../README.md)
