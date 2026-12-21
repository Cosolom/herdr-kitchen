#!/bin/sh
# Run the kitchen binary from the plugin root with the given arguments.
set -eu
root="${HERDR_PLUGIN_ROOT:-$(cd "$(dirname "$0")/.." && pwd)}"
exe="$root/target/release/kitchen"
if [ ! -x "$exe" ]; then
    echo "kitchen not built at $exe; run 'cargo build --release' in $root" >&2
    exit 1
fi
exec "$exe" "$@"
