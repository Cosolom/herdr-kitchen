# Kitchen: rebuild and restart without losing agents

Status: draft, 2026-11-26. Reviewed by Codex (xhigh) before writing; its findings are folded in.

## Intent

After every change to kitchen the author has to restart it by hand:
1. close the `bus` and `kitchen` (board) tabs;
2. `cargo build --release`;
3. `kitchen ensure`.

The release exe is locked while the bus or the board runs. The author wants one command for
this, with the agents surviving it.

The chef, the sous and the cooks are Claude sessions in their own Herdr panes. They call
`kitchen.exe` only briefly (`ask`, `done`, hooks), so they survive a rebuild as long as nothing
closes their panes and the restarted bus does not mistake the restart for a failure.

## Goals

- One command, `scripts/reload.ps1` (plus `reload.sh`), also offered as a plugin action
  "Kitchen: rebuild & restart".
- The kitchen keeps working while the code compiles; downtime is the few seconds of the swap.
- A failed build changes nothing.
- The agents keep their panes and sessions, and their tasks stay open.
- The inspector treats the restart as maintenance, not as a failure.

## Non-goals

- Restarting or re-prompting agents, or reloading their skills.
- Rolling back to the old exe after the swap (see Constraints).
- The stale-dialog case on any bus restart: question A is on the pass, but the pane already
  shows dialog B (found by the review, `bus/mod.rs:100`). It is a bug of every bus restart, not
  of reload; it gets a separate task.

## Anti-goals

- Closing any pane other than the bus's and the board's, including a pane the author split
  into their tab.
- Running against the live home with anything but the release exe of this checkout.
- Reporting success while the new bus is not running.

## Constraints

- **Windows:** a running exe cannot be overwritten. Hooks (`hooks.rs:57`) and the inspector's
  `jobs deliver` child (`inspector/exec.rs:434`) start `target\release\kitchen.exe` by absolute
  path at any time.
- **The ledger migrates on first open** (`main.rs:238`), before Herdr is reached. Once the new exe
  has run, the old one refuses the ledger. So there is no rollback after the swap: on a later
  failure the script says so and the new exe stays.
- **`HERDR_SESSION` alone does not isolate a run.** The ledger comes from `KITCHEN_HOME` /
  `KITCHEN_STATE_DIR`. A bus on a ledger whose panes it cannot see cancels its cooks' tasks
  (`bus/logic.rs:80`).
- **The first reload runs while the installed exe has no `shutdown` yet.**

## Approaches

- **A. Stop, build in place, start** (the first proposal). Simple, but the kitchen is down for
  the whole compile. The tab is found by its label, which is fragile. **Rejected after review.**
- **B. Build aside, then a short swap** (chosen).
- **C. A `kitchen reload` subcommand.** The exe would have to replace itself, which Windows
  forbids without extra tricks. **Rejected.**

## Design

### 1. The bus records its pane

On start, after taking `bus.lock`, the bus writes `state/bus.json`:
`{"pane_id": <HERDR_PANE_ID or null>, "pid": <pid>, "started_at": <rfc3339>}`.

### 2. `kitchen shutdown [--maintenance]`

Human or chef only (`require_human_or_chef`).

1. With `--maintenance`, write `state/maintenance` (rfc3339 timestamp) first.
2. Close the **board pane** (from `board.json`) and the **bus pane** (from `bus.json`). Only
   these recorded panes, and only if they exist in the snapshot. Close the pane, not the tab:
   - new `HerdrApi::close_pane` (`pane.close`);
   - Herdr closes the tab when its last pane goes;
   - a split neighbour survives.
3. No recorded bus pane, but `bus.lock` is held: refuse with "bus pane unknown; close the bus
   tab by hand". The bus may have been started by an old exe that wrote no `bus.json`.
4. Wait up to 15 s until `bus.lock` can be taken, i.e. the bus process is gone. Then release it.
5. Print what was closed.

### 3. Maintenance gate

While `state/maintenance` exists and is younger than 15 minutes:
- `ensure` and `open-board` refuse ("kitchen is being reloaded"), unless `ensure` is called
  with `--after-maintenance`. This stops the startup hook or the board action from starting
  the old exe mid-swap.
- An older marker is ignored and removed (a crashed reload must not lock the kitchen out).

### 4. Inspector on a maintenance start

When the bus starts and `state/maintenance` exists, runs left in phase `script` are finished
`UNKNOWN` with reason `maintenance`, and **no reaction ladder runs for them**. They are not
pushed to `interrupted`. The job runs again at its next due time.

The marker is not removed by the bus; `ensure --after-maintenance` removes it (§5).

### 5. `kitchen ensure --after-maintenance [--wait <secs>]`

- Like `ensure`, but it passes the maintenance gate.
- With `--wait`, it returns only after `bus.heartbeat` is newer than the moment it started the
  bus (the heartbeat is written after the bus subscribes). Otherwise it fails with "bus did not
  come up in N s; see its tab".
- After a successful wait it removes `state/maintenance`.
- `ensure` also stops treating every error from opening `bus.lock` as "bus running". Only a lock
  conflict means running; another I/O error is reported.

### 6. `scripts/reload.ps1`

Parameters:
- `-Root` (default: the plugin root, as `run-kitchen.ps1` finds it);
- `-InstallDir` (default `<Root>\target\release`);
- `-BuildDir` (default `<Root>\target\reload`).

The script takes the Herdr session and the kitchen home from its environment, like any kitchen
command. It never sets them.

1. **Lock.** Hold an exclusive handle on `<Root>\target\reload.lock` for the whole run. A
   second reload fails at once.
2. **Preflight.** Check that `cargo` is on PATH, else exit 1 before touching anything.
3. **Build aside.**
   - `cargo build --release --target-dir <BuildDir>`; a failure exits 1 with the build output.
   - Smoke: `<BuildDir>\release\kitchen.exe --version` must succeed.
   - Nothing is touched until here.
4. **Shutdown.** If the installed exe has the `shutdown` subcommand, run it with
   `--maintenance`. Otherwise run the one-time fallback below, and stop if it fails.
   - The fallback: close the tabs labelled `bus` and `kitchen` in `orcha` with `herdr tab close`.
   - Before closing, check that each of those tabs has a single pane.
   - Then write `state/maintenance` itself. The script finds the state dir as `kitchen status`
     resolves it; add `kitchen state-dir` if needed.
5. **Swap.**
   - Copy the new exe to `<InstallDir>\kitchen.exe.new`.
   - Then, up to 60 s: rename `kitchen.exe` to `kitchen.exe.old` (overwriting an older
     `.old`), then rename `kitchen.exe.new` to `kitchen.exe`. Retry each rename on a sharing
     error; a hook may be holding the file for a moment.
   - On timeout, report the holder if `Get-Process` can find it, then run
     `ensure --after-maintenance` with the **old** exe and exit 1. The ledger has not met the new
     exe yet, so the old one is still valid.
6. **Start.** `<InstallDir>\kitchen.exe ensure --after-maintenance --wait 60`.
   - On failure, report it and exit 1, keeping the new exe (no rollback, see Constraints).
7. **Report.** One line per step with its exit code, captured right after each step. Exit 0
   only if every step passed.

`reload.sh` does the same for Linux/macOS. A plain `mv` works there; no retries are needed.

### 7. Plugin action

`[[actions]]` "Kitchen: rebuild & restart" (Windows and Unix entries) runs the script the same
way the existing actions run `run-kitchen.ps1`.

### 8. Small fixes found on the way

- **`pane_env` carries `KITCHEN_STATE_DIR` when it is set.** Cooks in a custom state dir then
  find their ledger; the lab run of 2026-11-26 hit this.
- **`shell_line` quotes the exe path with `shell_quote`.** Today a `$` in the path would expand.
- **`FakeHerdr`:** `close_tab` and the new `close_pane` remove their panes from the snapshot. A
  test can then prove that a neighbour survived.

## Acceptance (kitchen-lab, isolated)

- **Setup:** a temp `KITCHEN_HOME` and `KITCHEN_STATE_DIR`, `HERDR_SESSION=kitchen-lab`, and
  an `-InstallDir` in the scratchpad holding a copy of the exe. The live install dir is never
  used.
- **Agents in place:** a lab tenant with a real cook (Haiku), and the bus and the board running
  from the copy.
- **Reload:** run it. The cook's `pane_id` and `agent_session` are unchanged, its task is open,
  the board and the bus are back, and the heartbeat is fresh.
- **Failed build:** make the build fail on purpose (a broken source in a scratch copy, or an
  invalid `-BuildDir`). Nothing is closed.
- **Split tab:** split the bus tab with a plain shell, then reload. The shell survives.
- **Two reloads at once:** the second fails on the lock.
- **The action:** run the plugin action once in the lab. That settles whether cargo is on the
  action's PATH.

## Calls made by Claude (check these)

1. Panes are closed with a new `close_pane`, not by tab, so a split neighbour survives.
2. The maintenance marker expires after 15 minutes.
3. Interrupted runs after maintenance end `UNKNOWN` without reactions; they are not re-queued.
   The next due time runs them.
4. There is no rollback after the swap. On a swap timeout, the old exe is restarted.
5. The first reload falls back to closing the tabs by label, after checking each has a single
   pane.
6. The stale-dialog bug on bus restart is a separate task.
