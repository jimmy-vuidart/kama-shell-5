#!/usr/bin/env bash
# Steam launch wrapper for Anno 117 benchmarking (Coquille vs GNOME).
#
# Steam Launch Options:
#   /home/jimmy/Projets/kama-shell-5/scripts/bench/launch-anno117.sh %command%
#
# Environment overrides:
#   BENCH_ROOT   Base directory for results (default: ~/benchmarks/anno117)
#   BENCH_LABEL  Override detected session name (e.g. coquille-no-scanout)
set -euo pipefail

if [[ $# -eq 0 ]]; then
    echo "Usage: $0 <game command...>" >&2
    exit 1
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BASE_CONF="$SCRIPT_DIR/mangohud-anno117.conf"

detect_session() {
    if [[ -n "${BENCH_LABEL:-}" ]]; then
        echo "$BENCH_LABEL"
        return
    fi
    local desktop="${XDG_CURRENT_DESKTOP:-${XDG_SESSION_DESKTOP:-unknown}}"
    case "${desktop,,}" in
        *coquille*) echo "coquille" ;;
        *gnome*)    echo "gnome" ;;
        *)
            if pgrep -x coquille >/dev/null 2>&1; then
                echo "coquille"
            elif pgrep -x gnome-shell >/dev/null 2>&1; then
                echo "gnome"
            else
                echo "${desktop,,}"
            fi
            ;;
    esac
}

SESSION="$(detect_session)"
TIMESTAMP="$(date +%Y%m%d_%H%M%S)"
BENCH_ROOT="${BENCH_ROOT:-$HOME/benchmarks/anno117}"
RUN_DIR="$BENCH_ROOT/$SESSION/$TIMESTAMP"
mkdir -p "$RUN_DIR"

# Build per-run MangoHud config with the dedicated output folder
RUN_CONF="$RUN_DIR/mangohud.conf"
cp "$BASE_CONF" "$RUN_CONF"
printf '\noutput_folder=%s\n' "$RUN_DIR" >> "$RUN_CONF"

# Save environment metadata for reproducibility checks
{
    echo "session=$SESSION"
    echo "timestamp=$TIMESTAMP"
    echo "xdg_current_desktop=${XDG_CURRENT_DESKTOP:-}"
    echo "xdg_session_type=${XDG_SESSION_TYPE:-}"
    echo "kernel=$(uname -r)"
    echo "cpu_governor=$(cat /sys/devices/system/cpu/cpu0/cpufreq/scaling_governor 2>/dev/null || echo unknown)"
    echo "command=$*"
} > "$RUN_DIR/env.txt"

COQUILLE_LOG="${XDG_STATE_HOME:-$HOME/.local/state}/coquille/session.log"
log_start_id=""
log_start_size=0
log_first_line=""
if [[ -f "$COQUILLE_LOG" ]]; then
    read -r log_start_id log_start_size < <(stat -c '%d:%i %s' "$COQUILLE_LOG") || true
    log_first_line="$(head -n 1 "$COQUILLE_LOG" 2>/dev/null || true)"
fi

collect_coquille_events() {
    local log_id log_size
    [[ -n "$log_start_id" ]] || return 0
    read -r log_id log_size < <(stat -c '%d:%i %s' "$COQUILLE_LOG" 2>/dev/null) || return 0
    # A new session can truncate session.log without changing its inode.
    [[ "$log_id" == "$log_start_id" && "$log_size" -ge "$log_start_size" ]] || return 0
    [[ "$log_start_size" == 0 || "$(head -n 1 "$COQUILLE_LOG")" == "$log_first_line" ]] || return 0
    dd if="$COQUILLE_LOG" iflag=skip_bytes,count_bytes skip="$log_start_size" \
        count="$((log_size - log_start_size))" status=none \
        | grep -E 'scanout (counters v1|render path changed|submission changed|presentation changed|submission failed)|variable refresh rate' \
        > "$RUN_DIR/coquille-game-events.log" || true
}

MONITOR_PID=""
cleanup() {
    collect_coquille_events
    if [[ -n "$MONITOR_PID" ]] && kill -0 "$MONITOR_PID" 2>/dev/null; then
        kill "$MONITOR_PID" 2>/dev/null || true
        wait "$MONITOR_PID" 2>/dev/null || true
    fi

}
trap cleanup EXIT

"$SCRIPT_DIR/monitor-session.sh" "$RUN_DIR" 1 &
MONITOR_PID=$!

export MANGOHUD=1
export MANGOHUD_CONFIGFILE="$RUN_CONF"

"$@"
