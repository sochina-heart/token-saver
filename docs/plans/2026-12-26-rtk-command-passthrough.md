# rtk 命令透传

## 背景与目标

Codex 的 rtk PreToolUse hook 会把 `cat` / `ls` / `git ...` 等命令改写成 `rtk read ...` / `rtk ls ...` / `rtk git ...`，并直接返回 rtk 压缩后的输出。token-saver 原先会剥掉命令前的 `rtk` 前缀，再按对应压缩器处理一次，导致 rtk 输出被二次压缩；文件正文保护也识别不了 `rtk read`，在级别 4 下可能截断文件内容。

目标：Codex 仍使用 rtk hook 时，token-saver 不对 rtk 产物二次处理，非 rtk 命令继续按原规则压缩。

## 使用场景

- Codex PreToolUse hook 把 Bash 命令改写为 `rtk ...` 后，请求经过 token-saver 代理。
- 一条复合命令的任一段以 `rtk` 开头（例如 `git status; echo ---; rtk read src/main.rs`）。
- 命令带 `cd <dir> &&`、环境变量赋值或使用 `/usr/bin/rtk` 等路径形式。

## 范围

包含：

- 原始命令任一段以 `rtk` 开头时整段输出透传，不再剥离 `rtk` 前缀二次压缩。
- `rtk read` 纳入文件读取正文保护兜底。
- 更新压缩器文档与命令覆盖约束。

不包含：

- 不改变 rtk hook 的安装或命令改写行为。
- 不实现 RTK proxy 的 CCR、原文回取或通用 pipeline。
- 不调整非 rtk 命令的压缩规则。

## 优先级

P1

## 验收标准

- `rtk read` / `rtk ls` / `rtk git ...` 在级别 2 和 4 下都返回 `passthrough`，输出与原文完全一致。
- 复合命令任一段以 `rtk` 开头时整段透传。
- `FOO=1 rtk ...`、`cd <dir> && rtk ...`、`/usr/bin/rtk ...` 同样透传。
- 普通非 rtk 命令的压缩结果不变。
- `rtk read` 通过文件正文保护检查。

## 当前状态

已实现并部署到本机服务（2026-12-26，token-saver.service 已重启）。

## 实现 / 变更记录

- 2026-12-26：新增 `invokes_rtk` / `command_uses_rtk` 识别，`Registry::compact` 对 rtk 命令提前返回 `passthrough`；`producer_reads_file` 补充 `read` 兜底；补充级别 2/4、前缀与复合命令测试，更新文档。
