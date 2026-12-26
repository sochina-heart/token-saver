#!/bin/sh
# Install a systemd user path unit that keeps Codex pointed at token-saver
# after magpie rewrites ~/.codex/config.toml.
set -eu

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
RUNTIME_SRC="$SCRIPT_DIR/codex-restore.sh"
RUNTIME_DST="$HOME/.local/bin/token-saver-codex-restore"
UNIT_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
SERVICE="$UNIT_DIR/token-saver-codex-restore.service"
PATH_UNIT="$UNIT_DIR/token-saver-codex-restore.path"
WANT_LINK="$UNIT_DIR/default.target.wants/token-saver-codex-restore.path"
CODEX_CONFIG="${CODEX_HOME:-$HOME/.codex}/config.toml"
TS_CONFIG="${TOKEN_SAVER_CONFIG:-${XDG_CONFIG_HOME:-$HOME/.config}/token-saver/config.json}"
GATEWAY_CONFIG="${MAGPIE_GATEWAY_CONFIG:-${XDG_CONFIG_HOME:-$HOME/.config}/magpie/gateway.json}"

dry_run=0
uninstall=0

for arg in "$@"; do
    case "$arg" in
        --dry-run) dry_run=1 ;;
        --uninstall) uninstall=1 ;;
        -h|--help)
            cat <<'EOF'
Usage: install-codex-restore.sh [--dry-run] [--uninstall]

Install a systemd user path unit that restores Codex's base URLs to
token-saver whenever magpie rewrites ~/.codex/config.toml.

  --dry-run    show what would change without writing files or touching systemd
  --uninstall  disable the path unit and remove installed files
EOF
            exit 0
            ;;
        *)
            echo "unknown option: $arg" >&2
            exit 2
            ;;
    esac
done

have_systemctl=0
if command -v systemctl >/dev/null 2>&1 && systemctl --user show-environment >/dev/null 2>&1; then
    have_systemctl=1
fi

if [ "$uninstall" -eq 1 ]; then
    if [ "$have_systemctl" -eq 1 ]; then
        if [ "$dry_run" -eq 1 ]; then
            echo '[dry-run] systemctl --user disable --now token-saver-codex-restore.path'
        else
            systemctl --user disable --now token-saver-codex-restore.path 2>/dev/null || true
        fi
    fi
    for path in "$PATH_UNIT" "$SERVICE" "$RUNTIME_DST" "$WANT_LINK"; do
        if [ -e "$path" ] || [ -L "$path" ]; then
            if [ "$dry_run" -eq 1 ]; then
                echo "[dry-run] remove $path"
            else
                rm -f "$path"
                echo "removed: $path"
            fi
        fi
    done
    if [ "$have_systemctl" -eq 1 ] && [ "$dry_run" -eq 0 ]; then
        systemctl --user daemon-reload
    fi
    echo "uninstalled; $CODEX_CONFIG was not modified"
    exit 0
fi

if [ ! -f "$RUNTIME_SRC" ]; then
    echo "error: runtime script not found: $RUNTIME_SRC" >&2
    exit 1
fi
if ! command -v python3 >/dev/null 2>&1; then
    echo "error: python3 is required by $RUNTIME_DST" >&2
    exit 1
fi

settings=$(python3 - "$TS_CONFIG" "$GATEWAY_CONFIG" <<'PY'
import json
import sys


def load_json(path):
    try:
        with open(path, encoding="utf-8") as fh:
            value = json.load(fh)
        return value if isinstance(value, dict) else {}
    except Exception:
        return {}


try:
    ts_port = int(load_json(sys.argv[1]).get("port", 8081))
except (TypeError, ValueError):
    ts_port = 8081
if not 1 <= ts_port <= 65535:
    ts_port = 8081

addr = load_json(sys.argv[2]).get("addr", "127.0.0.1:3425")
if not isinstance(addr, str) or not addr.strip():
    addr = "127.0.0.1:3425"
addr = addr.strip()
port_part = addr.rsplit(":", 1)[-1]
try:
    gateway_port = int(port_part)
except ValueError:
    gateway_port = 3425
print(f"{ts_port} {gateway_port} {addr}")
PY
)

IFS=' ' read -r ts_port gateway_port gateway_addr <<EOF
$settings
EOF

if [ "$ts_port" = "$gateway_port" ]; then
    echo "error: token-saver port ($ts_port) matches magpie gateway port ($gateway_port)." >&2
    echo "Set a different port in $TS_CONFIG before installing." >&2
    exit 1
fi

if [ ! -f "$TS_CONFIG" ]; then
    echo "note: $TS_CONFIG not found; runtime will use default port 8081" >&2
fi
if ! command -v token-saver >/dev/null 2>&1 && [ ! -x "$HOME/.local/bin/token-saver" ]; then
    echo "warning: token-saver binary not found; Codex will fail if redirected to 127.0.0.1:$ts_port" >&2
fi
if [ ! -f "$CODEX_CONFIG" ]; then
    echo "warning: $CODEX_CONFIG not found; the path unit will act once Codex creates it" >&2
fi

install_file() {
    src=$1
    dst=$2
    if [ -f "$dst" ] && cmp -s "$src" "$dst"; then
        echo "ok: $dst"
        return
    fi
    if [ "$dry_run" -eq 1 ]; then
        echo "[dry-run] install $dst"
        return
    fi
    mkdir -p "$(dirname "$dst")"
    install -m 755 "$src" "$dst"
    echo "installed: $dst"
}

write_if_changed() {
    dst=$1
    tmp=$(mktemp "${TMPDIR:-/tmp}/token-saver-unit.XXXXXX")
    cat > "$tmp"
    if [ -f "$dst" ] && cmp -s "$tmp" "$dst"; then
        rm -f "$tmp"
        echo "ok: $dst"
        return
    fi
    if [ "$dry_run" -eq 1 ]; then
        rm -f "$tmp"
        echo "[dry-run] write $dst"
        return
    fi
    mkdir -p "$(dirname "$dst")"
    mv "$tmp" "$dst"
    echo "wrote: $dst"
}

if [ "$CODEX_CONFIG" = "$HOME/.codex/config.toml" ]; then
    CODEX_CONFIG_UNIT='%h/.codex/config.toml'
else
    CODEX_CONFIG_UNIT="$CODEX_CONFIG"
fi

install_file "$RUNTIME_SRC" "$RUNTIME_DST"

write_if_changed "$SERVICE" <<EOF
[Unit]
Description=Restore Codex base URLs to token-saver

[Service]
Type=oneshot
ExecStart=%h/.local/bin/token-saver-codex-restore
EOF

write_if_changed "$PATH_UNIT" <<EOF
[Unit]
Description=Restore Codex base URLs to token-saver when magpie rewrites config.toml

[Path]
PathChanged=$CODEX_CONFIG_UNIT
PathModified=$CODEX_CONFIG_UNIT
Unit=token-saver-codex-restore.service

[Install]
WantedBy=default.target
EOF

if [ "$have_systemctl" -eq 1 ]; then
    if [ "$dry_run" -eq 1 ]; then
        echo '[dry-run] systemctl --user daemon-reload'
        echo '[dry-run] systemctl --user enable --now token-saver-codex-restore.path'
        echo '[dry-run] systemctl --user start token-saver-codex-restore.service'
    else
        systemctl --user daemon-reload
        systemctl --user enable --now token-saver-codex-restore.path
        systemctl --user start token-saver-codex-restore.service
        if ! systemctl --user is-active --quiet token-saver.service; then
            echo "warning: token-saver.service is not active; Codex will fail when redirected to 127.0.0.1:$ts_port" >&2
        fi
    fi
else
    echo "note: cannot reach user systemd; run these commands after installation:" >&2
    echo "  systemctl --user daemon-reload" >&2
    echo "  systemctl --user enable --now token-saver-codex-restore.path" >&2
fi

echo "token-saver port: $ts_port (magpie gateway: $gateway_addr)"
if [ -f "$CODEX_CONFIG" ]; then
    echo "current Codex base URLs:"
    grep -nE '^[[:space:]]*(openai_base_url|base_url)[[:space:]]*=' "$CODEX_CONFIG" || true
fi
