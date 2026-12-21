#!/bin/sh
# Rebuild kitchen and restart the bus and the board without losing the agents
# (Linux/macOS twin of reload.ps1; see there for the steps).
#
# Usage: reload.sh [--root DIR] [--install-dir DIR] [--build-dir DIR] [--wait SECS]
set -u

root="${HERDR_PLUGIN_ROOT:-$(cd "$(dirname "$0")/.." && pwd)}"
install_dir=""
build_dir=""
wait_s=60
while [ $# -gt 0 ]; do
    case "$1" in
        --root) root="$2"; shift 2 ;;
        --install-dir) install_dir="$2"; shift 2 ;;
        --build-dir) build_dir="$2"; shift 2 ;;
        --wait) wait_s="$2"; shift 2 ;;
        *) echo "unknown argument: $1" >&2; exit 2 ;;
    esac
done
install_dir="${install_dir:-$root/target/release}"
build_dir="${build_dir:-$root/target/reload}"
installed="$install_dir/kitchen"
built="$build_dir/release/kitchen"
mkdir -p "$root/target"
log="$root/target/reload.log"
logging=0 # the log belongs to whoever holds the lock

say() { echo "$1"; if [ "$logging" = 1 ]; then echo "$1" >> "$log"; fi; }
step() { if [ "$2" -eq 0 ]; then say "step $1: ok"; else say "step $1: failed ($2)"; fi; }
finish() {
    if [ -n "$1" ]; then msg="reload: failed at $1"; else msg="reload: ok"; fi
    say "$msg"
    command -v herdr >/dev/null 2>&1 && herdr notification show 'Kitchen reload' --body "$msg (log: $log)" >/dev/null 2>&1
    if [ -n "$1" ]; then exit 1; else exit 0; fi
}
# Run a command, echo its output to the terminal and the log; its exit code lands in $code
# (POSIX sh has no pipefail, so the code goes through a file).
logged() {
    rc="$root/target/reload.rc"
    { "$@"; echo $? > "$rc"; } 2>&1 | tee -a "$log"
    code=$(cat "$rc"); rm -f "$rc"
}

# 1. Lock: one reload at a time. Without flock, a lock dir holding the owner's pid; a dir
#    whose owner is gone (killed, rebooted) is taken over.
lockdir="$root/target/reload.lock.d"
if command -v flock >/dev/null 2>&1; then
    exec 9> "$root/target/reload.lock"
    if ! flock -n 9; then say "another reload is running"; step lock 1; finish lock; fi
else
    if ! mkdir "$lockdir" 2>/dev/null; then
        owner=$(cat "$lockdir/pid" 2>/dev/null || echo "")
        if [ -n "$owner" ] && kill -0 "$owner" 2>/dev/null; then
            say "another reload is running (pid $owner)"; step lock 1; finish lock
        fi
        rm -rf "$lockdir"
        mkdir "$lockdir" 2>/dev/null || { say "another reload is running"; step lock 1; finish lock; }
    fi
    echo $$ > "$lockdir/pid"
    trap 'rm -rf "$lockdir"' EXIT
fi
echo "reload $(date '+%Y-%m-%dT%H:%M:%S') root=$root install=$install_dir build=$build_dir" > "$log"
logging=1
step lock 0

# 2. Preflight.
if ! command -v cargo >/dev/null 2>&1 && [ -x "$HOME/.cargo/bin/cargo" ]; then PATH="$HOME/.cargo/bin:$PATH"; fi
if ! command -v cargo >/dev/null 2>&1; then say "cargo not found on PATH"; step cargo 1; finish cargo; fi
step cargo 0

# 3. Build aside. Each build gets the next number (the version's fourth part: 0.2.0.<n>); a
#    failed build does not use one up.
build_file="$root/target/build-number"
last=$(cat "$build_file" 2>/dev/null | tr -dc '0-9')
KITCHEN_BUILD=$(( ${last:-0} + 1 ))
export KITCHEN_BUILD
logged sh -c 'cd "$1" && cargo build --release --target-dir "$2"' sh "$root" "$build_dir"
step build "$code"
[ "$code" -eq 0 ] || finish build
printf '%s' "$KITCHEN_BUILD" > "$build_file"
if [ -x "$built" ]; then logged "$built" --version; else code=127; fi
step smoke "$code"
[ "$code" -eq 0 ] || finish smoke

# 4. Stage the new binary next to the installed one, before anything stops.
mkdir -p "$install_dir" && cp "$built" "$installed.new" && chmod +x "$installed.new" && cmp -s "$built" "$installed.new"
code=$?
step stage "$code"
[ "$code" -eq 0 ] || finish stage

restart_old() {
    "$installed" ensure --after-maintenance --wait 30 >> "$log" 2>&1 || "$installed" ensure >> "$log" 2>&1
    step restart-old $?
}

# 5. Shutdown. An installed binary without `shutdown` predates reload: the bus and board tabs
#    are closed by hand once; the reload goes on when the bus lock is free.
if [ -x "$installed" ]; then
    if "$installed" shutdown --help >/dev/null 2>&1; then
        logged "$installed" shutdown --maintenance
        step shutdown "$code"
        if [ "$code" -ne 0 ]; then restart_old; finish shutdown; fi
    else
        held=$("$built" bus-lock 2>/dev/null)
        if [ "$held" != "free" ]; then
            say "the installed binary has no 'shutdown': close the bus and kitchen tabs in orcha by hand, then rerun"
            step shutdown 1
            finish shutdown
        fi
        state_dir=$("$built" state-dir) && mkdir -p "$state_dir" && date -u '+%Y-%m-%dT%H:%M:%SZ' > "$state_dir/maintenance"
        step shutdown $?
    fi
fi

# 6. Swap: a running binary can be replaced by rename on Unix.
[ -x "$installed" ] && cp -p "$installed" "$installed.old"
mv -f "$installed.new" "$installed"
code=$?
step swap "$code"
if [ "$code" -ne 0 ]; then restart_old; finish swap; fi

# 7. Start from the new binary and wait for the bus.
logged "$installed" ensure --after-maintenance --wait "$wait_s"
step start "$code"
if [ "$code" -ne 0 ]; then
    say "the new binary stays installed (the ledger may be migrated); fix the cause, then run: kitchen ensure --after-maintenance"
    finish start
fi

# 8. Refresh the kitchen skills in every tenant from the new binary (built into it).
logged "$installed" install-skills
step skills "$code"
if [ "$code" -ne 0 ]; then
    say "the kitchen runs; refresh the skills by hand: kitchen install-skills"
    finish skills
fi
finish ""
