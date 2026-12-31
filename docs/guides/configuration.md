# 配置

配置优先级：命令行参数 > 配置文件 > 内置默认值。

默认配置文件路径：`$XDG_CONFIG_HOME/token-saver/config.json`，未设置 XDG 时使用 `~/.config/token-saver/config.json`。文件不存在时直接使用默认值。

```json
{
  "upstream": "",
  "port": 8081,
  "verbose": false,
  "dump_dir": "",
  "level": 2,
  "codex_auth": false
}
```

- `upstream`：留空时根据请求路径自动选择上游；也可以固定为例如 `https://api.openai.com`。
- `port`：代理监听端口，默认 `8081`。
- `verbose`：打印请求转发日志。
- `dump_dir`：调试目录，非空时保存当轮工具输出的原始内容、压缩后内容和元信息。
- `level`：压缩级别，`0` 到 `4`，默认 `2`。数字越大保留越少。`0` 全部透传；`1` 使用更宽松的上限；`2` 保持当前默认阈值；`3` 收紧上限，并对未匹配的 Bash 日志做 ANSI / 进度条 / 相邻重复行清理；`4` 在 `3` 的基础上截断未匹配的超长 Bash 日志。行数不够但单行或少行超过字符阈值时，级别 4 也会按字符截断并留下省略标记。`cat` / `sed` / `nl` / `head`、源码 `tail`、抽不出命令的 `exec`、普通 MCP 业务结果和 YAML 输出在各级都保持透传。未匹配的合法 JSON 输出会做无损空白压缩；级别 4 下超长 JSON 数组再按元素截断，并保持可解析。JSON 无法解析时改走未匹配清理，级别 4 下超长半截 JSON 会按字符截断。会话进行中切换 `level` 或修改配置，只会改变之后新轮的压缩字节，可能带来一次额外的 prompt cache miss。
- `codex_auth`：是否允许代理读取 `$CODEX_HOME/auth.json`（默认 `~/.codex/auth.json`）并将 Codex 订阅令牌附加到 Codex 上游请求，默认 `false`。开启后也可用 `--codex-auth` 覆盖。
- 请求体上限：`32MB`。超过上限的请求返回 `400`，解压后超过上限的 zstd 请求返回 `413`，不会转发到上游。

常用 CLI 参数：

```text
token-saver [--config PATH] [--port PORT] [--upstream URL] [--verbose] [--dump-compacted DIR] [--level N] [--codex-auth]
token-saver env [--host HOST] [--port PORT] [--config PATH]
token-saver gain [flags]
token-saver --version
```

`tks` 是 `token-saver` 的短别名，上面这些命令都可以写成 `tks ...`，例如 `tks gain`。

Codex 订阅登录的用户信息会在开启 `codex_auth` / `--codex-auth` 后从 `$CODEX_HOME/auth.json`（默认 `~/.codex/auth.json`）读取；默认关闭，避免本机任意调用方借用订阅凭据。

---

返回 [文档索引](../README.md) · [项目 README](../../README.md)
