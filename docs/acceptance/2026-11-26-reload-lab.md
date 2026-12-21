# Acceptance: rebuild and restart (kitchen-lab, 2026-11-26)

## Setup

- Herdr session `kitchen-lab` only. The author's default session and the live install
  (`target\release\kitchen.exe`) were not touched.
- The lab server was started with `KITCHEN_HOME` pointing at a throwaway home and the inherited
  `HERDR_*` variables stripped. **This matters:** starting any Herdr server runs the plugin's
  startup hook (`kitchen ensure`) with the linked exe. With the author's plugin config it would
  have opened a lab bus on the live ledger.
- The old lab workspaces were closed. Tenant `lab`: an empty git repo, workspace `lab`.
- The install dir was a scratch folder holding a copy of the live release exe. That exe predates
  `shutdown`, so the first reload exercised the one-time fallback.
- Script: `powershell -NoProfile -File scripts\reload.ps1 -Root C:\projects\herdr-kitchen
  -InstallDir <scratch>`. This is Windows PowerShell 5.1, as the plugin action uses.

## Run

| Step | Result |
|---|---|
| `ensure` with the old exe | The bus and the board run from the scratch exe. |
| Reload 1 (old installed exe, no `shutdown`) | Fallback: `closed tab w8:t2`, `closed tab w8:t3`, swap, `started bus …; opened board …; bus is up`, `reload: ok`. `bus.json` was written; the maintenance marker was gone afterwards. The old exe stayed as `kitchen.exe.old`. |
| A real cook (Haiku, `spawn --force`) | Its folder-trust dialog landed on the pass as question #1 (raw screen). |
| Reload 2 (normal path), question #1 still open | `closed board w8:p5; closed bus w8:p4`. This confirms the `pane.close` method name. `reload: ok`. Question #1 was still on the pass, and the new bus filed no duplicate. |
| Trust answered in the pane | The cook ran: session `66e5f381-…`, pane `w7:p2`. |
| Split tab: a shell split into the bus tab (`w8:p8`), then reload 3 | `reload: ok`. `w8:p8` survived in the bus's old tab. The cook kept pane `w7:p2`, session `66e5f381-…` and its open task. The heartbeat was fresh (written the same second). |
| `kitchen message 1 --text "Reply only: PONG"` after the reload | The cook answered `PONG`. |
| Failed build: `-Root` set to a copy of the repo with a syntax error in `src/lib.rs` | `step build: failed (101)`, `reload: failed at build`. Herdr's pane list was identical before and after. |
| Two reloads at once | The second: `another reload is running …`, `reload: failed at lock`. The first: `reload: ok`. |
| `herdr plugin action list` | It shows "Kitchen: rebuild & restart". |

## Findings

- **The second reload truncated the first one's log.** It did so before it found the lock taken.
  Fixed in both scripts: the log is written only by the run that holds the lock. A rerun showed
  the first run's full log.
- **Starting the lab server runs the startup hook with the linked exe.** Without a throwaway
  `KITCHEN_HOME` in the server's environment, that hook would use the author's home. This is
  pre-existing and now noted in this log. Older lab runs were lucky: the live bus held the live
  lock.

## Rerun after the Codex review fixes

This rerun used a fresh throwaway home. The old exe was again a copy of the live release.

- **The startup hook** opened the bus and the board from the old exe on that home. Their panes
  carry no `agent_session`, so the new "never close a pane with an agent session" guard lets
  them close.
- **The first try failed at the new `stage` step, before anything stopped.** Windows PowerShell
  had no `Get-FileHash` (its module did not load). The copy is now checked with .NET SHA-256.
- **Fallback, second try:** `closed pane w1:p2`, `closed pane w1:p3` (panes now, not tabs),
  `reload: ok`. The old bus ran from a different exe path than the install dir. The wait for it
  now goes through the state dir's `bus.lock` (`kitchen bus-lock`), so this case passed.
- **Normal path:** a real cook (Haiku) was running, with a shell split into the bus tab, then
  reload. `reload: ok`. The shell survived. The cook kept pane `w2:p2` and session
  `865fccd9-…`, and answered `PONG2` afterwards.

## Not covered

- **The plugin action itself was not invoked.** Without parameters it reloads the linked
  checkout's `target\release`, which is the live install; running that is the author's call.
  Whether `cargo` is on the action's PATH is therefore not settled. The script prepends
  `~\.cargo\bin` when `cargo` is missing, and the lab server's PATH would not have told us about
  the author's server anyway.
- **A swap timeout** (a process holding the exe for over 60 s). Renaming a running exe works on
  Windows, so the swap never had to retry in the lab.
- **A scheduled job interrupted by the reload.** It is covered by
  `restart_in_maintenance_runs_no_reactions`.
- **`reload.sh`**: syntax-checked only (no Linux/macOS host).
