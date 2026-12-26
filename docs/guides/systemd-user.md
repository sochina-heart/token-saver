# 作为 systemd 用户服务运行（Linux）

长期使用时建议把二进制安装到用户目录，并交给 systemd 管理：

1. 安装二进制并写入配置：

```bash
install -Dm755 target/release/token-saver ~/.local/bin/token-saver
ln -sfn token-saver ~/.local/bin/tks
mkdir -p ~/.config/token-saver
cat > ~/.config/token-saver/config.json <<'EOF'
{
  "upstream": "",
  "port": 8081,
  "verbose": false,
  "dump_dir": "",
  "level": 2
}
EOF
```

`upstream` 和 `port` 按实际环境修改。`upstream` 留空时按请求路径选择上游；`port` 不能与已有服务冲突。

2. 创建用户服务单元 `~/.config/systemd/user/token-saver.service`：

```ini
[Unit]
Description=token-saver -- Codex CLI tool-output compaction proxy
After=network-online.target

[Service]
Type=simple
ExecStart=%h/.local/bin/token-saver --config %h/.config/token-saver/config.json
Restart=on-failure
RestartSec=2

[Install]
WantedBy=default.target
```

3. 启用并启动：

```bash
systemctl --user daemon-reload
systemctl --user enable --now token-saver.service
systemctl --user status token-saver.service
curl -s http://127.0.0.1:8081/health
```

4. 日常管理：

```bash
systemctl --user restart token-saver.service
systemctl --user stop token-saver.service
journalctl --user -u token-saver.service -f
```

用户级服务默认在用户登录后启动；如需开机即运行（无需登录），执行 `loginctl enable-linger $USER`。

更新版本时重新构建并执行 `install -Dm755 target/release/token-saver ~/.local/bin/token-saver` 和 `ln -sfn token-saver ~/.local/bin/tks`，再重启服务即可。日常查看节省统计用 `tks gain`。

## magpie 切换后自动恢复 Codex 配置

如果 Codex 的链路上还有 magpie，magpie 切换供应商时会重写 `~/.codex/config.toml`，把地址改回 magpie 网关并绕过 token-saver。运行仓库里的安装脚本，可幂等配置 systemd path 监听：

```bash
./scripts/install-codex-restore.sh
```

脚本会安装 `~/.local/bin/token-saver-codex-restore`，写入 `~/.config/systemd/user/token-saver-codex-restore.{service,path}` 并启用 path 单元。之后每次 `config.toml` 被改写，脚本都会把指向 magpie 网关的 `openai_base_url` / `base_url` 改回 token-saver 配置的端口，日志在 `~/.local/state/token-saver/codex-restore.log`。

`--dry-run` 只显示将要执行的变更，`--uninstall` 卸载监听与脚本。恢复逻辑不修改 token-saver 配置；脚本读取 `~/.config/token-saver/config.json` 的 `port`（缺省 `8081`）和 `~/.config/magpie/gateway.json` 的 `addr`（缺省 `127.0.0.1:3425`）。

---

返回 [文档索引](../README.md) · [项目 README](../../README.md)
