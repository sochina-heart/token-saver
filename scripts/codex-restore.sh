#!/bin/sh
# Point Codex's local base URLs at token-saver after magpie rewrites config.toml.
set -eu

CODEX_CONFIG="${CODEX_HOME:-$HOME/.codex}/config.toml"
TS_CONFIG="${TOKEN_SAVER_CONFIG:-${XDG_CONFIG_HOME:-$HOME/.config}/token-saver/config.json}"
GATEWAY_CONFIG="${MAGPIE_GATEWAY_CONFIG:-${XDG_CONFIG_HOME:-$HOME/.config}/magpie/gateway.json}"
LOG="${XDG_STATE_HOME:-$HOME/.local/state}/token-saver/codex-restore.log"
PORT_OVERRIDE="${TOKEN_SAVER_PORT:-}"

[ -f "$CODEX_CONFIG" ] || exit 0

tmp="${CODEX_CONFIG}.tks.$$"
trap 'rm -f "$tmp"' 0 HUP INT TERM

if python3 - "$CODEX_CONFIG" "$tmp" "$TS_CONFIG" "$GATEWAY_CONFIG" "$PORT_OVERRIDE" "$LOG" <<'PY'
import datetime
import json
import os
import re
import sys
from urllib.parse import urlsplit, urlunsplit

src, dst, ts_path, gateway_path, port_override, log_path = sys.argv[1:7]


def load_json(path):
    try:
        with open(path, encoding="utf-8") as fh:
            value = json.load(fh)
        return value if isinstance(value, dict) else {}
    except Exception:
        return {}


port = None
if port_override:
    try:
        port = int(port_override)
    except ValueError:
        port = None
if port is None:
    try:
        port = int(load_json(ts_path).get("port", 8081))
    except (TypeError, ValueError):
        port = 8081
if not 1 <= port <= 65535:
    port = 8081

gateway = load_json(gateway_path).get("addr", "127.0.0.1:3425")
if not isinstance(gateway, str) or not gateway.strip():
    gateway = "127.0.0.1:3425"
raw_gateway = gateway.strip() if "://" in gateway else "http://" + gateway.strip()
parsed_gateway = urlsplit(raw_gateway)
gateway_host = (parsed_gateway.hostname or "127.0.0.1").lower()
gateway_port = parsed_gateway.port or 3425

if gateway_port == port:
    sys.exit(10)

target = f"127.0.0.1:{port}"
loopback_hosts = {"127.0.0.1", "localhost", "::1", gateway_host}

with open(src, encoding="utf-8") as fh:
    text = fh.read()

line_re = re.compile(r'^(\s*(?:openai_base_url|base_url)\s*=\s*")([^"]+)(".*)$', re.M)
changes = []


def rewrite(match):
    url = match.group(2)
    try:
        parsed = urlsplit(url)
        url_port = parsed.port
    except ValueError:
        return match.group(0)
    if (
        parsed.scheme == "http"
        and (parsed.hostname or "").lower() in loopback_hosts
        and url_port == gateway_port
    ):
        new_url = urlunsplit((parsed.scheme, target, parsed.path, parsed.query, parsed.fragment))
        changes.append((url, new_url))
        return match.group(1) + new_url + match.group(3)
    return match.group(0)


updated = line_re.sub(rewrite, text)
if not changes:
    sys.exit(10)

with open(dst, "w", encoding="utf-8") as fh:
    fh.write(updated)
os.chmod(dst, os.stat(src).st_mode & 0o7777)

os.makedirs(os.path.dirname(log_path), exist_ok=True)
stamp = datetime.datetime.now().astimezone().strftime("%F %T")
with open(log_path, "a", encoding="utf-8") as fh:
    for old_url, new_url in changes:
        fh.write(f"{stamp} {old_url} -> {new_url}\n")
        print(f"{old_url} -> {new_url}")
PY
then
    mv "$tmp" "$CODEX_CONFIG"
else
    rc=$?
    rm -f "$tmp"
    [ "$rc" -eq 10 ] && exit 0
    exit "$rc"
fi
