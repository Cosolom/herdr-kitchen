# Rebuild and restart without losing agents: implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `scripts/reload.ps1` (and a plugin action) rebuilds kitchen aside, then swaps the exe
and restarts the bus and the board. The agents keep their panes, and the inspector treats the
restart as maintenance.

**Architecture:**
- **What the Rust side adds:**
  - the bus records its pane (`bus.json`);
  - `kitchen shutdown --maintenance` closes the recorded bus and board panes and leaves a
    maintenance marker;
  - `ensure` and `open-board` refuse while the marker is fresh;
  - `ensure --after-maintenance --wait N` passes the gate, waits for a fresh heartbeat, and
    clears the marker;
  - the inspector skips reactions for runs interrupted by maintenance.
- **What the script orchestrates:** build to `target\reload`, shutdown, swap with retries, start.

**Tech Stack:** Rust (clap, fs4, chrono, serde_json), PowerShell 7 / POSIX sh, Herdr socket API.

**Spec:** `docs/superpowers/specs/2026-11-26-kitchen-reload-design.md`

## Global Constraints

- **Branches:** work on `main` in `C:\projects\herdr-kitchen`, per AGENTS.md since 2026-11-26.
- **Live home:** never run a dev build against the live home (`C:\Users\you\kitchen-home`). Lab only:
  `HERDR_SESSION=kitchen-lab` plus a temp `KITCHEN_HOME` and `KITCHEN_STATE_DIR`, and a scratch
  `-InstallDir` for the script. Strip the inherited `HERDR_SOCKET_PATH`, `HERDR_PANE_ID`,
  `HERDR_TAB_ID` and `HERDR_WORKSPACE_ID`.
- **The live install:** never touch `target\release\kitchen.exe` while testing. Running the
  reload on the live session is the author's call.
- **Maintenance marker:** `<state>/maintenance`, an rfc3339 timestamp. It is fresh for **15
  minutes**; an older one is removed and ignored.
- **Waits:**
  - `shutdown` waits up to **15 s** for `bus.lock` to free;
  - the swap retries for up to **60 s**;
  - `ensure --wait` defaults to **60 s** in the script.
- **Bus record:** `<state>/bus.json`, `{"pane_id": string|null, "pid": number, "started_at":
  rfc3339}`.
- **Process:** TDD with `FakeHerdr` and an in-memory ledger. `cargo test` and
  `cargo clippy --all-targets` must be clean after each task.

## Review Focus

1. **A split tab.** Only the recorded pane closes; the neighbour stays in the snapshot. Test:
   `shutdown_closes_only_the_recorded_panes` (Task 3).
2. **A stale `bus.json`** (its pane is gone or reused by another tab). Close only if the pane
   exists and `bus.lock` is held, and never close a pane that a live kitchen agent owns. Test:
   `shutdown_never_closes_an_agent_pane` (Task 3).
3. **An expired marker from a crashed reload.** It must not block `ensure` forever. Test:
   `an_expired_marker_is_removed_and_ignored` (Task 1).
4. **A bus that never comes up.** `ensure --wait` fails, and a heartbeat older than the start
   does not count. Test: `ensure_wait_ignores_an_old_heartbeat` (Task 4).
5. **A `bus.lock` I/O error that is not contention.** It is reported, not read as "running".
   Test: `bus_lock_state_reports_contention_only` (Task 1).

---

### Task 1: Maintenance marker, bus record, lock state

**Files:**
- Create: `src/maintenance.rs` (registered in `src/lib.rs`)
- Modify: `src/bus/mod.rs` (`record_pane`, `recorded_pane`, `lock_held`; the call in `run`)
- Test: in the same files

**Interfaces:**
- Produces:
  - `maintenance::set(state_dir: &Path) -> anyhow::Result<()>`
  - `maintenance::active(state_dir: &Path) -> bool`: true when the marker exists and is younger
    than `maintenance::TTL` (15 min). An expired or unreadable marker is removed.
  - `maintenance::clear(state_dir: &Path) -> anyhow::Result<()>`
  - `bus::record_pane(state_dir: &Path, pane_id: Option<&str>) -> anyhow::Result<()>` and
    `bus::recorded_pane(state_dir: &Path) -> Option<String>`.
    - `run` calls `record_pane(lock_path.parent(), std::env::var("HERDR_PANE_ID").ok())` right
      after `acquire_lock`.
  - `bus::lock_held(lock_path: &Path) -> anyhow::Result<bool>`:
    - `Ok(true)` on lock contention (fs4 `lock_contended_error` / `WouldBlock` / Windows error
      33);
    - `Ok(false)` once taken (and released at once);
    - `Err` on any other I/O error.

- [ ] **Step 1: Failing tests**
  - `marker_roundtrip`: `set` → `active`, then `clear` → not active.
  - `an_expired_marker_is_removed_and_ignored`: write a timestamp 16 min old → `!active` and the
    file is gone.
  - `bus_records_its_pane`: `record_pane(dir, Some("w1:p3"))` → `recorded_pane == Some("w1:p3")`.
    Also `None` → `None`.
  - `bus_lock_state_reports_contention_only`: free → `Ok(false)`; held by `acquire_lock` →
    `Ok(true)`.
- [ ] **Step 2: Run** `cargo test --lib maintenance:: bus::`. Expected: FAIL (missing items).
- [ ] **Step 3: Implement** the items above.
- [ ] **Step 4: Run** the same. Expected: PASS. Then `cargo test`.
- [ ] **Step 5: Commit** `feat: maintenance marker, bus pane record, bus lock state`.

### Task 2: `close_pane` and an honest fake

**Files:**
- Modify: `src/herdr/mod.rs` (trait), `src/herdr/client.rs`, `src/herdr/fake.rs`
- Test: `src/herdr/fake.rs` tests (or `src/herdr/mod.rs` tests)

**Interfaces:**
- Produces:
  - `HerdrApi::close_pane(&self, pane_id: &str) -> anyhow::Result<()>`. The client calls
    `pane.close` with `{"pane_id": …}`; Task 7 confirms the method name in the lab.
  - `FakeHerdr`: `close_pane` logs `close_pane <id>` and removes that pane. `close_tab` now
    removes every pane whose `tab_id` matches, and the tab itself.

- [ ] **Step 1: Failing test** `fake_close_pane_keeps_the_neighbour`:
  - setup: two panes in tab `tab-x` (add the second with its `tab_id` set to `tab-x`);
  - `close_pane(a)` leaves `b`;
  - `close_tab("tab-x")` removes `b`.
- [ ] **Step 2: Run** it. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test`. Expected: PASS. Existing tests that relied on `close_tab`
  leaving panes in the snapshot must still pass; fix them only if they asserted on that.
- [ ] **Step 5: Commit** `feat(herdr): close_pane; the fake removes closed panes`.

### Task 3: `kitchen shutdown [--maintenance]`

**Files:**
- Modify: `src/commands/setup.rs` (`pub fn shutdown`), `src/main.rs` (`Cmd::Shutdown { maintenance: bool }`)
- Test: `src/commands/setup.rs` tests

**Interfaces:**
- Consumes:
  - Task 1: `maintenance::set`, `bus::recorded_pane`, `bus::lock_held`;
  - Task 2: `close_pane`;
  - `board_pane`.
- Produces: `pub fn shutdown(ctx: &Ctx, maintenance: bool) -> anyhow::Result<String>`.
  - Calls `require_human_or_chef`. With `maintenance`, runs `maintenance::set` first.
  - Closes the board pane if it exists in the snapshot.
  - Closes the bus pane if it is recorded, exists and `lock_held`.
  - Never closes a pane where `ledger.agent_by_pane` finds a live agent.
  - Lock held but no recorded live pane: error "bus pane unknown; close the bus tab by hand".
    The marker stays, which is fine: it expires.
  - Then polls `lock_held` until `false`, up to 15 s; the wait is a parameter in tests.
  - Output: `closed board <pane>; closed bus <pane>`, or `nothing running`.

- [ ] **Step 1: Failing tests**
  - `shutdown_closes_only_the_recorded_panes`:
    - setup: `ensure` (board recorded); the bus pane recorded with `record_pane`; a neighbour
      pane in the bus tab; the bus lock not held;
    - expected: `close_pane` for the board and the bus panes, and the neighbour still in the
      snapshot.
    - Hold the lock in a thread released after 100 ms to cover the wait.
  - `shutdown_never_closes_an_agent_pane`: `bus.json` points at a cook's pane → that pane is not
    closed.
  - `shutdown_with_maintenance_sets_the_marker`.
  - `shutdown_refuses_an_unrecorded_running_bus`: lock held, no `bus.json` → error, nothing
    closed.
  - `shutdown_from_a_cook_is_refused`.
- [ ] **Step 2: Run** `cargo test --lib commands::setup`. Expected: FAIL.
- [ ] **Step 3: Implement**, plus the CLI entry: `Shutdown { #[arg(long)] maintenance: bool }`.
- [ ] **Step 4: Run** `cargo test`. Expected: PASS.
- [ ] **Step 5: Commit** `feat: kitchen shutdown`.

### Task 4: The maintenance gate and `ensure --after-maintenance --wait`

**Files:**
- Modify: `src/commands/setup.rs` (`ensure`, `open_board`), `src/main.rs`
  (`Cmd::Ensure { after_maintenance: bool, wait: Option<u64> }`), `src/inspector/exec.rs`
  (`Inspector::new`)
- Test: `src/commands/setup.rs` tests, `src/inspector/exec.rs` tests

**Interfaces:**
- Consumes: Task 1.
- Produces:
  - `pub struct EnsureOpts { pub after_maintenance: bool, pub wait: Option<std::time::Duration> }`
    (Default: both off).
  - `pub fn ensure_with(ctx: &Ctx, exe: &Path, o: &EnsureOpts) -> anyhow::Result<String>`;
    `ensure(ctx, exe)` stays as `ensure_with(.., &Default::default())`.
  - Gate: `maintenance::active` and `!after_maintenance` → error "kitchen is being reloaded
    (maintenance since <ts>)". `open_board` applies the same gate.
  - The bus check uses `lock_held` (Task 1): `Err` is propagated, not read as running.
  - With `wait`: note `t0` before starting the bus. Poll `<state>/bus.heartbeat` until its
    rfc3339 value is `> t0`, every 500 ms. On timeout: error "bus did not come up in N s; see
    its tab". On success with `after_maintenance`: `maintenance::clear`.
    - If the bus was already running, the wait still needs a beat newer than `t0`. The bus
      beats on every subscribe and every ~30 s.
    - Rule on this if the beat cadence is longer: the spec wants "a fresh heartbeat", so accept
      `age < HEARTBEAT_MAX_AGE_S` when the bus was not started by this call.
  - `Inspector::new`: if `maintenance::active(&state_dir)`, call
    `ledger.fail_interrupted_runs("maintenance")` and keep `interrupted` empty (no reactions).
    Otherwise behave as today.

- [ ] **Step 1: Failing tests**
  - `ensure_refuses_during_maintenance` and `open_board_refuses_during_maintenance`.
  - `ensure_after_maintenance_starts_and_clears_the_marker`: a thread writes a fresh heartbeat
    after 100 ms; `wait` is 2 s → Ok, marker gone.
  - `ensure_wait_ignores_an_old_heartbeat`: the heartbeat is from before the call, nothing writes
    a new one, `wait` is 300 ms → Err containing "did not come up". The marker stays.
  - `restart_in_maintenance_runs_no_reactions`, modelled on `restart_fails_interrupted_runs`:
    `maintenance::set(state)` before the new `Inspector::new` → reason `maintenance`, and
    `h.state("server", "server!run")` is `None` or streak 0.
- [ ] **Step 2: Run** `cargo test --lib commands::setup inspector::`. Expected: FAIL.
- [ ] **Step 3: Implement**, plus the CLI flags: `ensure [--after-maintenance] [--wait <secs>]`.
- [ ] **Step 4: Run** `cargo test`. Expected: PASS.
- [ ] **Step 5: Commit** `feat: maintenance gate; ensure --after-maintenance --wait; quiet restart for the inspector`.

### Task 5: Small fixes (pane env, shell line)

**Files:**
- Modify: `src/commands/mod.rs` (`pane_env`), `src/commands/setup.rs` (`shell_line`)
- Test: same files

**Interfaces:**
- Produces:
  - `pane_env` adds `KITCHEN_STATE_DIR` when `std::env::var_os("KITCHEN_STATE_DIR")` is set.
    Read it via `ctx.state_dir`, but only when that differs from the default
    `config::state_dir_from(home, None)`.
  - `shell_line(exe, args)`: Windows `& <shell_quote(exe)> args`; Unix `<shell_quote(exe)> args`.

- [ ] **Step 1: Failing tests**
  - `pane_env_carries_a_custom_state_dir`: the Kit's state dir is non-default, so the key is
    present.
  - `shell_line_quotes_a_dollar`: an exe at `C:/a$b/kitchen.exe` → contains `'C:/a$b/kitchen.exe'`.
- [ ] **Step 2: Run.** Expected: FAIL.
- [ ] **Step 3: Implement.** Update existing assertions that matched the old double-quoted
  form.
- [ ] **Step 4: Run** `cargo test`. Expected: PASS.
- [ ] **Step 5: Commit** `fix: pane env carries a custom state dir; quote the exe in pane commands`.

### Task 6: `scripts/reload.ps1`, `reload.sh`, plugin action, docs

**Files:**
- Create: `scripts/reload.ps1`, `scripts/reload.sh`
- Modify: `herdr-plugin.toml` (two `[[actions]]`: `reload-windows`, `reload-unix`, title
  "Kitchen: rebuild & restart", contexts as the existing global actions), `README.md`
  (commands table + a "Rebuild" note), `AGENTS.md` (replace "The release exe is locked…" with
  "use `scripts\reload.ps1`")

**Interfaces:**
- Consumes: the CLI from Tasks 3–4. The installed exe's `shutdown --help` exit code says
  whether the subcommand exists.
- Produces: `reload.ps1 [-Root <dir>] [-InstallDir <dir>] [-BuildDir <dir>] [-Wait 60]`.
  - Steps and exit codes exactly as spec §6.
  - Every step prints `step <name>: ok|failed (<code>)`.
  - The final line is `reload: ok` or `reload: failed at <step>`.

- [ ] **Step 1: Write the scripts** per spec §6:
  - **Lock:** `[IO.File]::Open(<Root>\target\reload.lock, OpenOrCreate, ReadWrite, None)`, held
    in a variable until the end.
  - **Cargo check:** `Get-Command cargo`.
  - **Build:** `cargo build --release --target-dir $BuildDir`; check `$LASTEXITCODE` right
    after.
  - **Smoke:** `& $new --version`.
  - **Shutdown, or the fallback:** the fallback uses `herdr tab list` / `pane list` JSON, finds
    `orcha` tabs labelled `bus` and `kitchen` with a single pane, closes them with
    `herdr tab close`, then writes the marker to the state dir that `& $installed status`
    resolves. If that is awkward, ruling: add a hidden `kitchen state-dir` subcommand in this
    task with a test.
  - **Swap:** `Copy-Item` to `.new`, then a `Move-Item -Force` retry loop.
  - **On swap timeout:** `ensure --after-maintenance` with the old exe, then exit 1.
  - **Start:** `& $installed ensure --after-maintenance --wait $Wait`.
  - `reload.sh` is the same logic, with `flock` if available and `mv`.
- [ ] **Step 2: Dry check.** Lab env (Global Constraints). With a scratch `-InstallDir` holding a
  copy of a debug exe, run `reload.ps1 -InstallDir <scratch> -BuildDir <scratch2>`. Expected:
  `reload: ok`, with the bus and the board back in the lab.
- [ ] **Step 3: Run** `cargo test` and `cargo clippy --all-targets`. Expected: clean.
- [ ] **Step 4: Commit** `feat: scripts/reload (rebuild aside, swap, restart) and the plugin action`.

### Task 7: Lab acceptance

- [ ] **Step 1:** Lab env as in Global Constraints. Set up:
  - a lab tenant;
  - the bus and the board started from a scratch install dir (`ensure` run with that exe);
  - one real cook (Haiku), hired with `spawn --force` as in the adopt lab run.
  - Record the cook's `pane_id` and `agent_session`.
- [ ] **Step 2:** Run `reload.ps1 -InstallDir <scratch>`. Expected:
  - `reload: ok`;
  - the cook's pane and session are unchanged and its task is open (`kitchen status`);
  - the board and the bus are back, and `bus.heartbeat` is fresh;
  - `pane.close` worked: this confirms the method name (Task 2).
- [ ] **Step 3: Failed build.** `-BuildDir` pointing at an unwritable path, or `-Root` at a copy
  with a syntax error. Expected: `reload: failed at build`, nothing closed.
- [ ] **Step 4: Split tab.** Split the bus tab with a plain shell, then reload. The shell
  survives.
- [ ] **Step 5: Two reloads at once.** The second prints a lock failure.
- [ ] **Step 6: The plugin action.** Run it once in the lab (`herdr --session kitchen-lab plugin
  action …` or the menu). Note whether `cargo` was found. If not, ruling: the script prepends
  `$env:USERPROFILE\.cargo\bin` to PATH when cargo is missing.
- [ ] **Step 7:** Write `docs/acceptance/2026-11-26-reload-lab.md` and commit
  `docs: reload lab acceptance`.
- [ ] **Step 8:** Clean up the lab workspaces and stop the lab server.
