#!/bin/sh
# statusline-cost.sh: a minimal Claude Code status line that also reports the session's cost to
# Herdr, so kitchen can read it (`tokens.cost` of the pane): budgets and the board's $ need it.
#
# Install: copy to ~/.claude/statusline-kitchen.sh, make it executable, and set in
# ~/.claude/settings.json:  "statusLine": { "type": "command", "command": "~/.claude/statusline-kitchen.sh" }
# If you already have a status line, add only the `herdr pane report-metadata` call to it.
# Needs `jq`.

input=$(cat)
model=$(printf '%s' "$input" | jq -r '.model.display_name // ""')
cost=$(printf '%s' "$input" | jq -r '.cost.total_cost_usd // empty | . * 100 | round / 100 | tostring')

if [ -n "$cost" ] && [ -n "${HERDR_PANE_ID:-}" ]; then
  ("${HERDR_BIN_PATH:-herdr}" pane report-metadata "$HERDR_PANE_ID" --source claude-cost \
    --token "cost=\$$cost" >/dev/null 2>&1 &)
fi

printf '%s%s\n' "$model" "${cost:+  \$$cost}"
