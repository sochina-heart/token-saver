# Token Saver 文档导航

本目录按职责组织项目文档；项目入口见 [README](../README.md)。

## 使用与运维

| 文档 | 内容 |
|---|---|
| [使用示例](guides/usage.md) | 启动、健康检查、执行 Codex 任务、`tks gain` 节省统计、CLI 帮助 |
| [配置](guides/configuration.md) | 配置文件、CLI 参数、压缩级别、Codex 认证 |
| [已内置的压缩器](guides/compactors.md) | 命令覆盖范围与复合命令分段压缩 |
| [systemd 用户服务](guides/systemd-user.md) | Linux 用户目录安装、systemd 单元与日常管理 |
| [日志与调试](guides/logging-debugging.md) | JSONL 记录、健康检查、调试转储 |
| [开发](guides/development.md) | 格式、测试与发布构建命令 |

## 需求与实现

| 文档 | 内容 |
|---|---|
| [命令覆盖需求](requirements-command-coverage.md) | 尚未实现的 P2 命令、明确透传的边界与压缩行为规则 |
| [复合命令分段压缩](plans/2026-12-25-compound-command-compaction.md) | 需求背景、使用场景、范围、验收标准与实现记录 |
| [rtk 命令透传](plans/2026-12-26-rtk-command-passthrough.md) | 避免与 Codex rtk hook 二次压缩，`rtk` 前缀命令整段透传 |
| [Codex zstd 请求体解码](plans/2026-12-26-codex-zstd-request-decoding.md) | 解码 Codex 0.180 的 zstd 压缩请求体后走压缩与日志链路 |
| [Prompt cache 历史冻结与命中率指标](plans/2026-12-26-prompt-cache-freeze-and-hit-rate.md) | 只压新轮工具输出、旧历史字节冻结，并记录上游 prompt cache 命中率 |
| [Prompt cache 改写阈值与会话熔断](plans/2026-12-26-prompt-cache-threshold-and-breaker.md) | 小收益不改写；缓存命中异常时会话级临时回退透传（无模型调用） |
| [截断输出原文回取](plans/2026-12-26-recall-truncated-output.md) | 全量归档原文与 `recall_id`，回取/清理/过期、严格省略标记与归档失败回退原文（`recall_error`） |
| [压缩器 panic 兜底](plans/2026-12-27-compactor-panic-fallback.md) | 压缩器匹配或压缩 panic 时回退原文并记 `<compactor>/error` |
| [透传缺口优化](plans/2026-12-28-passthrough-gap-optimization.md) | 带标签分隔符复合命令切分、单行超长输出截断、缓存 miss 遥测与统计口径改进 |
| [压缩率与缓存命中率扩展优化](plans/2026-12-29-compression-cache-hit-expansion.md) | JSON 无损压缩与字符阈值截断、命令匹配归一化、缓存命中稳定性与回归护栏 |
| [带标记复合命令的连续命令段](plans/2026-12-29-compound-trailing-commands.md) | 有分隔标记但含连续命令时按标记切开，混合段不二次切分 |
| [压缩覆盖率与透传归因改进](plans/2026-12-31-compression-coverage-and-diagnostics.md) | JSON 失败回退截断、非 Bash 查询工具覆盖、透传原因标记与统计可读性、日志轮转 |

## 安全与扫描

| 文档 | 内容 |
|---|---|
| [代码扫描与安全扫描报告](cs/2026-12-27-code-security-scan.md) | 2026-12-27 扫描结果、已修复项与剩余可接受告警归档 |

## 发布

| 文档 | 内容 |
|---|---|
| [版本说明](release-notes.md) | 当前版本内容与版本号规则 |

## 维护约定

- 新增文档先判断职责，放入 `guides/`、`plans/` 等对应目录；文件名按主题或日期命名，不强制统一前缀
- 根 [README](../README.md) 只保留项目概览、工作方式、快速开始和索引入口；操作细节写入本目录
- 新增、移动或重命名文档时，同步更新本索引和根 README 的文档表，并校验相对链接
