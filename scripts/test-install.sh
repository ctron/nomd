#!/usr/bin/env bash
# End-to-end test of `nomd setup`, `nomd service`, `nomd doctor` and
# `nomd doctor --repair` with the real per-user service manager (systemd --user on
# Linux, launchd on macOS).
#
# It installs into the real home directory and starts a service, so it only
# runs in CI (or with NOMD_INSTALL_TEST=1 on a throwaway machine).
#
# usage: scripts/test-install.sh path/to/nomd

set -euo pipefail

if [ "${CI:-}" != "true" ] && [ "${NOMD_INSTALL_TEST:-}" != "1" ]; then
    echo "This test installs nomd into your home directory and starts a service." >&2
    echo "It only runs in CI, or with NOMD_INSTALL_TEST=1 on a throwaway machine." >&2
    exit 2
fi

src=${1:?usage: $0 path/to/nomd}
src=$(cd "$(dirname "$src")" && pwd)/$(basename "$src")

password=correct-horse-battery
port=18080
port2=18090
work=$(mktemp -d)
stubs="$work/stubs"
bin="$HOME/.local/bin"
case "$(uname -s)" in
    Linux) os=linux ;;
    Darwin) os=macos ;;
    *) echo "unsupported OS" >&2; exit 2 ;;
esac

step() { printf '\n\033[1m== %s\033[0m\n' "$*"; }
fail() { echo "FAIL: $*" >&2; exit 1; }

# Does a server answer on 127.0.0.1:$1? Prints the version it reports.
server_version() {
    curl -s -o /dev/null -D - --max-time 2 "http://127.0.0.1:$1/api/me" \
        | tr -d '\r' | awk -F': ' 'tolower($1) == "x-nomd-version" { print $2 }'
}
expect_up() {
    local v
    for _ in $(seq 1 40); do
        v=$(server_version "$1" || true)
        if [ -n "$v" ]; then
            echo "server on port $1 answers (version $v)"
            return 0
        fi
        sleep 0.25
    done
    fail "no server on port $1"
}
expect_down() {
    for _ in $(seq 1 40); do
        if [ -z "$(server_version "$1" || true)" ]; then
            echo "nothing answers on port $1"
            return 0
        fi
        sleep 0.25
    done
    fail "a server still answers on port $1"
}

service_file() {
    case $os in
        linux) echo "${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/nomd.service" ;;
        macos) echo "$HOME/Library/LaunchAgents/io.github.ctron.nomd.plist" ;;
    esac
}
service_pid() {
    case $os in
        linux) systemctl --user show -p MainPID --value nomd.service ;;
        macos) launchctl print "gui/$(id -u)/io.github.ctron.nomd" 2>/dev/null | awk '$1 == "pid" { print $3 }' ;;
    esac
}
server_config() {
    case $os in
        linux) echo "${XDG_CONFIG_HOME:-$HOME/.config}/nomd/server.toml" ;;
        macos) echo "$HOME/Library/Application Support/nomd/server.toml" ;;
    esac
}
checksum() { cksum "$@" | awk '{ print $1 }'; }

on_exit() {
    local status=$?
    if [ $status -ne 0 ]; then
        step "Failed; diagnostics"
        nomd_cmd=$src
        for c in "$work/apps/nomd" "$bin/nomd"; do
            if [ -x "$c" ]; then nomd_cmd=$c; break; fi
        done
        "$nomd_cmd" service status || true
        "$nomd_cmd" service logs -n 50 || true
        cat "$(service_file)" 2>/dev/null || true
        cat "$(server_config)" 2>/dev/null || true
    fi
    rm -rf "$work"
}
trap on_exit EXIT

# A stand-in for Claude Code on PATH, so setup also sets up the agent hooks.
# Of its CLI it only knows `mcp get|add|remove`, keeping the registration in
# ~/.claude.json like the real one.
mkdir -p "$stubs" "$work/download"
cat >"$stubs/claude" <<'EOF'
#!/bin/sh
state="$HOME/.claude.json"
[ "$1" = mcp ] || exit 1
case "$2" in
    get) [ -f "$state" ] ;;
    remove) rm -f "$state" ;;
    add)
        while [ $# -gt 0 ] && [ "$1" != "--" ]; do shift; done
        printf '{"mcpServers":{"nomd":{"command":"%s"}}}\n' "$2" >"$state"
        ;;
    *) exit 1 ;;
esac
EOF
chmod +x "$stubs/claude"
export PATH="$stubs:$bin:$PATH"

# "Download" the binary
cp "$src" "$work/download/nomd"
chmod +x "$work/download/nomd"

step "First setup"
printf '%s\n' "$password" | "$work/download/nomd" setup --local --port $port --username ci --yes
[ -x "$bin/nomd" ] || fail "setup did not install $bin/nomd"
[ "$(command -v nomd)" = "$bin/nomd" ] || fail "nomd on PATH is $(command -v nomd)"
[ -f "$(service_file)" ] || fail "no service file at $(service_file)"
grep -q "$bin/nomd" "$(service_file)" || fail "the service does not run $bin/nomd"
grep -q "127.0.0.1:$port" "$(server_config)" || fail "server.toml does not bind 127.0.0.1:$port"
expect_up $port
[ "$(server_version $port)" = "$(nomd --version | awk '{ print $2 }')" ] || fail "server version differs from the binary"
nomd sessions
nomd doctor
grep -q "nomd hook claude" "$HOME/.claude/settings.json" || fail "no claude hooks in ~/.claude/settings.json"
grep -q '"command":"nomd"' "$HOME/.claude.json" || fail "the MCP server was not registered with claude"

step "Running setup again changes nothing"
before_cfg=$(checksum "$(server_config)")
before_svc=$(checksum "$(service_file)")
before_hooks=$(checksum "$HOME/.claude/settings.json")
before_pid=$(service_pid)
nomd setup --yes </dev/null
[ "$(checksum "$(server_config)")" = "$before_cfg" ] || fail "server.toml changed"
[ "$(checksum "$(service_file)")" = "$before_svc" ] || fail "the service file changed"
[ "$(checksum "$HOME/.claude/settings.json")" = "$before_hooks" ] || fail "the claude hooks changed"
[ "$(service_pid)" = "$before_pid" ] || fail "the service was restarted ($before_pid -> $(service_pid))"

step "service install on an identical install"
nomd service install

step "Change the network settings"
nomd setup --network --port $port2 --yes </dev/null
grep -q "0.0.0.0:$port2" "$(server_config)" || fail "server.toml does not bind 0.0.0.0:$port2"
expect_up $port2
expect_down $port
nomd sessions
nomd doctor

step "Stop and start"
nomd service stop
expect_down $port2
if nomd doctor; then fail "doctor passed with the service stopped"; fi
nomd service start
expect_up $port2
nomd service restart
expect_up $port2
nomd service status

step "Move the binary, then doctor --repair"
mkdir -p "$work/apps"
mv "$bin/nomd" "$work/apps/nomd"
if "$work/apps/nomd" doctor; then fail "doctor passed after the binary was moved"; fi
"$work/apps/nomd" doctor --repair --yes </dev/null
grep -q "$work/apps/nomd" "$(service_file)" || fail "the service does not run the moved binary"
grep -q "$work/apps/nomd" "$HOME/.claude/settings.json" || fail "the claude hooks were not repointed"
grep -q "$work/apps/nomd" "$HOME/.claude.json" || fail "the MCP server was not registered again"
expect_up $port2
"$work/apps/nomd" doctor
"$work/apps/nomd" sessions

step "Uninstall"
"$work/apps/nomd" service uninstall
[ ! -e "$(service_file)" ] || fail "the service file is still there"
expect_down $port2
[ -f "$(server_config)" ] || fail "uninstall removed the server config"

step "All good"
