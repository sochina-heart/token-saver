# Codex zstd 请求体解码

## 背景与目标

Codex 0.180 在 `POST /backend-api/codex/responses` 上使用 `Content-Encoding: zstd` 压缩请求体。token-saver 之前直接把请求体按 JSON 解析，解析失败后原样透传，既不压缩工具输出也不写 `proxy.jsonl`。

目标：在代理入口解压 zstd 请求体后再走现有压缩与日志链路；转发上游时去掉 `Content-Encoding` 发送明文 JSON。

## 使用场景

- Codex CLI / Codex app-server 经 8082 代理发送带 `content-encoding: zstd` 的 Responses 请求。
- 请求体压缩格式非法或使用了不支持的编码时，回退为原始字节透传。

## 范围

包含：

- 支持 `Content-Encoding: zstd`（大小写不敏感、允许首尾空白）的请求体解压。
- 解码成功后，上游请求移除 `content-encoding` 头并发送解压/改写后的 JSON。
- 解码失败或其它编码时保持原请求体和原始头透传。
- 新增端到端代理测试，覆盖 zstd 正常压缩改写、非法 zstd 回退透传。

不包含：

- 不处理 gzip / brotli 等其它请求体编码。
- 不实现 WebSocket upgrade 代理；Codex 的 WebSocket 尝试失败后仍走 POST 回退路径。
- 不修改响应体的编码处理。

## 优先级

P1

## 验收标准

- 带 `content-encoding: zstd` 的 Responses 请求能够正常压缩工具输出，并写入 `proxy.jsonl`。
- 转发到上游的请求不再带 `content-encoding: zstd`，上游收到合法 JSON。
- 非法 zstd 请求体按原字节和原头透传，不报 5xx。
- 现有全部测试通过。

## 当前状态

已实现并部署到本机服务；2026-12-26 用新 Codex 会话验证 `proxy.jsonl` 新增 `/backend-api/codex/responses` 记录，`rtk read` 命令为 `passthrough`。

## 实现 / 变更记录

- 2026-12-26：`Cargo.toml` 增加 `zstd = "0.13"`；`handle_request` 增加 zstd 请求体解码，解码后移除上游 `content-encoding`；新增 `handler_decodes_zstd_request_and_drops_content_encoding` 测试。
