#!/usr/bin/env bash
# kitchen subtasks script: a skeleton. Copy it into the tenant repo (e.g.
# scripts/kitchen-subtasks.sh) and point `subtasks_cmd` at it in kitchen.toml.
#
# Kitchen runs it in the tenant root with:
#   KITCHEN_TENANT  the tenant id
#   KITCHEN_TASK    the cook's task id (the umbrella task)
# It must print ONE JSON object on stdout within 60 s:
#   {"source": "<tracker>", "items": [
#     {"id": "...", "parent": "<immediate parent id; KITCHEN_TASK for a first-level child>",
#      "title": "...", "state": "done|in_progress|review|blocked|open",
#      "spent_min": 0, "closed": "YYYY-MM-DD", "url": "https://..."}  # last three optional
#   ]}
# Every descendant of KITCHEN_TASK, at any depth, in tracker order. A non-zero exit fails the
# run; the first stderr line becomes the message on the board.
set -euo pipefail

task="${KITCHEN_TASK:?KITCHEN_TASK is not set}"

# 1. Fetch the task's descendants with the tenant's own tracker tooling and credentials,
#    for example a YouTrack or ClickUp CLI, or curl with a token from the repo's .env:
#      tree_json="$(your-tracker-cli subtasks --recursive "$task" --json)"
# 2. Map each tracker state onto done | in_progress | review | blocked | open.
# 3. Print the JSON above (jq is handy: jq -n --argjson t "$tree_json" '...').

echo "kitchen-subtasks: not implemented for this tracker yet" >&2
exit 1
