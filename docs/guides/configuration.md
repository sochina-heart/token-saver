# 配置

配置优先级：命令行参数 > 配置文件 > 内置默认值。

默认配置文件路径：`$XDG_CONFIG_HOME/token-saver/config.json`，未设置 XDG 时使用 `~/.config/token-saver/config.json`。文件不存在时直接使用默认值。

```json
{
  "upstream": "",
  "port": 8081,
  "verbose": false,
  "dump_dir": "",
  "level": 2
}
```

- `upstream`：留空时根据请求路径自动选择上游；也可以固定为例如 `https://api.openai.com`。
- `port`：代理监听端口，默认 `8081`。
- `verbose`：打印请求转发日志。
- `dump_dir`：调试目录，非空时保存当轮工具输出的原始内容、压缩后内容和元信息。
- `level`：压缩级别，`0` 到 `4`，默认 `2`。数字越大保留越少。`0` 全部透传；`1` 使用更宽松的上限；`2` 保持当前默认阈值；`3` 收紧上限，并对未匹配的 Bash 日志做 ANSI / 进度条 / 相邻重复行清理；`4` 在 `3` 的基础上截断未匹配的超长 Bash 日志。`cat` / `sed` / `nl` / `head`、源码 `tail`、抽不出命令的 `exec`、普通 MCP 业务结果在各级都保持透传。
- 请求体上限：`32MB`。超过上限的请求返回 `400`，不会转发到上游。

常用 CLI 参数：

```text
token-saver [--config PATH] [--port PORT] [--upstream URL] [--verbose] [--dump-compacted DIR] [--level N]
token-saver env [--host HOST] [--port PORT] [--config PATH]
token-saver gain [flags]
token-saver --version
```

`tks` 是 `token-saver` 的短别名，上面这些命令都可以写成 `tks ...`，例如 `tks gain`。

Codex 订阅登录的用户信息会尝试从 `$CODEX_HOME/auth.json`（默认 `~/.codex/auth.json`）读取。

---

返回 [文档索引](../README.md) · [项目 README](../../README.md)
