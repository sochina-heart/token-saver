# Token Saver

本地代理，用于在请求发往模型之前压缩 coding agent 的工具输出，减少无效 token 消耗。项目使用 Rust 编写，配置和启动都以 CLI 为主。

> 当前版本仅针对 **Codex CLI** 使用场景整理和验证。

## 当前支持范围

- 仅适用于 Codex CLI，请求走 OpenAI Responses API（`/v1/responses`）。
- 只提供本地代理端口和 CLI，不包含前端页面（没有 `/ui`、`/api/stats`）。
- Claude Code 或其它客户端的协议处理代码仍保留在仓库中，但当前不保证可用，也不作为推荐用法。

## 工作方式

```text
Codex CLI
   │  OPENAI_BASE_URL=http://127.0.0.1:8081/v1
   ▼
token-saver
   │  读取 tool output
   │  识别 Codex exec_command 外层的 Chunk ID / Output 信封
   │  压缩执行输出
   │  还原信封
   ▼
上游 API
```

代理会处理请求中的历史 tool 输出：压缩后的内容仍随请求发送，但统计和调试记录只针对当轮新产生的工具结果。改写请求时只替换对应的工具输出字段，其余 JSON 字节保持原样。节省统计用 `token-saver gain` 或短别名 `tks gain` 查看。

## 快速开始

1. 构建：

```bash
cargo build --release --bin token-saver
```

2. 启动代理（默认监听 `127.0.0.1:8081`）：

```bash
./target/release/token-saver --port 8081
```

3. 让 Codex 指向本地端口：

```bash
export OPENAI_BASE_URL=http://127.0.0.1:8081/v1
```

也可以直接使用环境变量辅助命令：

```bash
eval "$(./target/release/token-saver env --port 8081)"
```

然后照常运行 `codex`。查看节省统计可以用短别名：

```bash
tks gain
```

## 文档

完整文档导航见 [docs/README.md](docs/README.md)。

| 文档 | 内容 |
|---|---|
| [使用示例](docs/guides/usage.md) | 启动、健康检查、执行 Codex 任务、查看压缩统计、CLI 帮助 |
| [配置](docs/guides/configuration.md) | 配置文件、CLI 参数、压缩级别、认证 |
| [已内置的压缩器](docs/guides/compactors.md) | 命令覆盖范围与复合命令分段压缩 |
| [systemd 用户服务](docs/guides/systemd-user.md) | Linux 用户目录安装、systemd 单元与日常管理 |
| [日志与调试](docs/guides/logging-debugging.md) | JSONL 记录、健康检查、调试转储 |
| [开发](docs/guides/development.md) | 格式、测试与发布构建命令 |
| [命令覆盖需求](docs/requirements-command-coverage.md) | 尚未实现的 P2 命令与透传约束 |
| [复合命令分段压缩需求](docs/plans/2026-12-25-compound-command-compaction.md) | 该功能的背景、范围、验收与实现记录 |
| [rtk 命令透传需求](docs/plans/2026-12-26-rtk-command-passthrough.md) | 避免与 Codex rtk hook 二次压缩的背景、范围与验收 |
| [Codex zstd 请求体解码需求](docs/plans/2026-12-26-codex-zstd-request-decoding.md) | 解码 zstd 请求体的背景、范围与验收 |
| [Prompt cache 历史冻结与命中率指标](docs/plans/2026-12-26-prompt-cache-freeze-and-hit-rate.md) | 只压新轮输出、冻结历史字节并记录命中率 |
| [Prompt cache 改写阈值与会话熔断](docs/plans/2026-12-26-prompt-cache-threshold-and-breaker.md) | 小收益不改写、命中异常时会话级回退透传（无模型调用） |
| [截断输出原文回取](docs/plans/2026-12-26-recall-truncated-output.md) | 全量归档原文与 `recall_id`，回取/清理/过期、严格省略标记与失败回退 |
| [gain --failures 错误回退统计](docs/plans/2026-12-27-gain-failures-error-fallback.md) | 在失败统计中单独汇总 `<compactor>/error` 与 `recall_failed` 回退 |
| [压缩器 panic 兜底](docs/plans/2026-12-27-compactor-panic-fallback.md) | 压缩器匹配或压缩 panic 时回退原文并记 `<compactor>/error` |
| [透传缺口优化](docs/plans/2026-12-28-passthrough-gap-optimization.md) | 带标签分隔符复合命令切分、单行超长输出截断、缓存 miss 遥测与统计口径改进 |
| [压缩率与缓存命中率扩展优化](docs/plans/2026-12-29-compression-cache-hit-expansion.md) | JSON 无损压缩与字符阈值截断、命令匹配归一化、缓存命中稳定性与回归护栏 |
| [带标记复合命令的连续命令段](docs/plans/2026-12-29-compound-trailing-commands.md) | 有分隔标记但含连续命令时按标记切开，混合段不二次切分 |
| [压缩覆盖率与透传归因改进](docs/plans/2026-12-31-compression-coverage-and-diagnostics.md) | JSON 失败回退截断、非 Bash 查询工具覆盖、透传原因标记与统计可读性、日志轮转 |
| [代码扫描与安全扫描报告](docs/cs/2026-12-27-code-security-scan.md) | 2026-12-27 扫描结果、已修复项与剩余可接受告警归档 |
| [版本说明](docs/release-notes.md) | 当前版本内容与版本号规则 |

## 许可证

MIT License，详见 [LICENSE](LICENSE)。