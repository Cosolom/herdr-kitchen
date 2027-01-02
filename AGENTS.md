# herdr-kitchen — agent entry point (development)

> **Asked to install or set up kitchen for a user?** Follow [`SETUP.md`](SETUP.md). The rest of
> this file is for developing kitchen.

Kitchen is a Herdr plugin that runs many projects ("tenants") at once.
- A **chef** sits in the `orcha` workspace.
- One **sous** runs per tenant workspace and hires **cooks**: one Claude Code session per task.
- Every question an agent waits on lands on one queue, **the pass**, routed by a deterministic
  **bus** (Rust) over the Herdr socket API and a SQLite ledger.

## Read first

> **`docs/private/`** is the author's private repository (specs, plans, acceptance logs,
> history), a separate git repo ignored by this one; a public clone has none of it. Write new
> specs to `docs/private/specs/`, plans to `docs/private/plans/` (not the skills' default
> `docs/superpowers/`), and commit them in that repo. A local pre-commit hook refuses real
> tenant names, paths and emails in this repo.

1. [`docs/private/history/2026-11-origin-and-decisions.md`](docs/private/history/2026-11-origin-and-decisions.md):
   why kitchen exists, the author's requirements, every decision, current status, next steps.
2. [`docs/private/specs/2026-11-20-kitchen-design.md`](docs/private/specs/2026-11-20-kitchen-design.md):
   the design (the binding spec). §8 has the phases; §11 lists the calls Claude made.
3. [`docs/design/`](docs/design/README.md): the approved visual design for the TUI.
4. [`README.md`](README.md): what kitchen is, install, and the list of user docs in `docs/`
   (install, configuration, board, phone, cooks, inspector, commands, development). User-facing
   behavior is documented on the topic's page there; the README stays a short front page.
5. Plans: `docs/private/plans/`. Acceptance logs: `docs/private/acceptance/`.

## Status

- **Phase 1 (bus, ledger, CLI, skills, chef/sous/cook flow):** done, on `main`.
- **Phase 2 (TUI, commis, `plan` autonomy, releases):** done, on `main`
  (plan `docs/private/plans/2026-11-21-kitchen-phase2.md`). Then the board became one
  cockpit (agent thread, chef as the top row, mouse, badges) and agents resume like Herdr
  agents: plan `docs/private/plans/2026-11-22-kitchen-thread.md`, binding addendum
  `docs/private/specs/2026-11-22-kitchen-board-and-resume.md`. Still open: live checks in
  the author's session, release (push, tag, relink: author's OK), a working day on
  acme/nova/market.
- **Phase 3 (history, inspector, scheduled checks, chef drift, budgets):** the inspector
  (scheduled checks, checkups, routines, the inspector tab) is on `main` (spec
  `docs/private/specs/2026-11-23-kitchen-inspector-design.md`, plan
  `docs/private/plans/2026-11-23-kitchen-inspector.md`). Run live in `kitchen-lab` on
  2026-11-23: notify → escalate → page_me → ack → recovered with script checks; that run found
  the WSL-bash bug (fixed). Not yet run live: checkups and routines (scheduled cooks), chef
  jobs, a real tenant's `checks.toml` (nova). Chef drift and budgets are next.
- **Cook subtasks** (progress of an umbrella task from its tracker subtasks, via a tenant
  `subtasks_cmd`): spec `docs/private/specs/2026-11-26-kitchen-subtasks-design.md`, plan
  `docs/private/plans/2026-11-26-kitchen-subtasks.md`. Run live in `kitchen-lab` on
  2026-11-26 with a stub script. acme has the first real script
  (`C:\projects\acme-docs\scripts\kitchen-subtasks.sh`, YouTrack, wired in the live
  `kitchen.toml`). Not yet: seen live on a real acme cook; nova (ClickUp).
- **Adopting a thread** (an existing Claude session becomes a cook: chef `assign --session
  --name`, sous `spawn --resume`; ledger v5): spec
  `docs/private/specs/2026-11-26-kitchen-adopt-design.md`, plan
  `docs/private/plans/2026-11-26-kitchen-adopt.md`. Run live in `kitchen-lab` on
  2026-11-26 (`docs/private/acceptance/2026-11-26-adopt-lab.md`). Not yet: a real sous hiring one, a
  real umbrella thread.
- **The input box** (every text input but the filter: a rounded box that word-wraps, grows to 8
  rows, has a cursor, Alt+Enter new line, bracketed paste; `ratatui-textarea`): spec
  `docs/private/specs/2026-11-27-kitchen-input-box-design.md`, plan
  `docs/private/plans/2026-11-27-kitchen-input-box.md`. Run in `kitchen-lab` on 2026-11-28
  (`docs/private/acceptance/2026-11-28-input-box-lab.md`): a 3-line message reached Claude whole;
  Shift+Enter and Ctrl+J arrive through Herdr as Enter. Not yet: a real paste, a real Shift+Enter
  from the author's terminal, the live install (reload is the author's call).
  Since 2026-12-15 a paste on Windows (keys, no `Event::Paste`) is read as one: a burst of
  text keys with a line break inside goes into the box whole (`tui::burst`). Found live: a
  pasted letter sent its first line to the sous. Lab test `lab_paste_into_the_board`. Not yet
  seen live (reload is the author's call).
  Since 2027-01-02 an Insert with no modifier in the burst is the terminal's paste key too. Found
  live: a 2049-key paste ran as hotkeys and the board closed. Later that day, the same with a
  Backspace in it: now no stray key breaks a paste (16 text keys and a line break, or 64 text
  keys without one; the stray key is left out and logged with its place), and a paste with no box
  open only says so. Where the stray keys come from is not known.
  Since 2026-12-20 (canvas `Thread` prop `input = typing + paste`; spec: the input box design,
  "A long paste as a token") a paste of 3+ lines or over 800 characters goes into a box as
  `[Pasted text #N +M lines]`, as in Claude Code's prompt; Backspace / Delete take it whole,
  the cursor steps over it, a send puts the text back. Ctrl+Del / Ctrl+Backspace delete a word
  (the crate had only Alt). Not yet seen live (no ledger migration; reload is the author's call).
- **Compact and restart an agent** (2026-12-20, canvas `Thread` prop `footer`): the thread
  title's `⇲ compact C` (chef, sous, cook) types `/compact`; `↻ restart R` (chef and sous
  only, asks y / n) types `/clear`, waits for the pane to rest, then `/kitchen-chef` or
  `/kitchen-sous` (`commands::agent::compact` / `restart`). Both only while the agent rests
  (dim buttons, a status line says why). Lab test `lab_clear_reports_a_new_session`: Herdr
  reports the new session after `/clear` and the session's name is kept. No ledger
  migration. Not yet seen live (reload is the author's call).
- **Agent settings** (every launched agent gets `--settings` with `agent_settings`, default
  `outputStyle = "Concise"`, only for keys the user and project leave unset): spec
  `docs/private/specs/2026-11-30-kitchen-agent-settings-design.md`, plan
  `docs/private/plans/2026-11-30-kitchen-agent-settings.md`. Run in `kitchen-lab` on
  2026-11-30 (`docs/private/acceptance/2026-11-30-agent-settings-lab.md`). Known gap: Herdr's own
  restore after a Herdr restart resumes agents without kitchen's flags. Since 2026-12-02 cooks
  also start with `promptSuggestionEnabled = false` (a sous took a cook's greyed suggestion for
  typed text); not yet seen live.
- **Handing a task to a cook on the topic** (`kitchen spawn --to <cook>`: a done cook gets it at
  once, a busy one right after its `done`; ledger v6 `handoffs`): spec
  `docs/private/specs/2026-11-30-kitchen-handoff-design.md`, plan
  `docs/private/plans/2026-11-30-kitchen-handoff.md`. Not yet run live.
- **Escalation status and the sous's report** (`kitchen jobs report`: the sous brings its
  finding on a handed check back; a pass question whose ack / assign `fix-<job>` options kitchen
  carries out; the inspector shows the escalation's path and is redrawn per the canvas; ledger
  v7): spec `docs/private/specs/2026-11-30-kitchen-escalation-status-design.md`, plan
  `docs/private/plans/2026-11-30-kitchen-escalation-status.md`. Run in `kitchen-lab` on
  2026-11-30 (`docs/private/acceptance/2026-11-30-escalation-status-lab.md`). Not yet: the live install
  (reload migrates the live ledger to v7: author's call), a real acme sous.
- **Agent tab names** (every tenant agent's Herdr tab is `<name>@<tenant>`: `sous@acme`,
  `security@nova`; `kitchen ensure` renames live agents' older tabs): spec
  `docs/private/specs/2026-11-30-kitchen-agent-names-design.md`, plan
  `docs/private/plans/2026-11-30-kitchen-agent-names.md`. Run in `kitchen-lab` on 2026-11-30
  (`docs/private/acceptance/2026-11-30-agent-names-lab.md`). Not yet: the live install.
- **Pausing checks** (all, a tenant, a job, a check; inspector buttons, `p` / `P`,
  `kitchen jobs pause --all | T | T/JOB | T/JOB/CHECK`; ledger v8 `holds`): spec
  `docs/private/specs/2026-12-01-kitchen-pause-design.md`, plan
  `docs/private/plans/2026-12-01-kitchen-pause.md`. Not yet: run live (reload migrates the
  live ledger to v8: author's call).
- **One reaction per job run** (2026-12-01): `create_task`, `run_runbook` and `escalate` fire
  once per bad run of a job, not per check; scheduled cooks leave the last free slot to the
  sous (unless `max_cooks = 1`). Not yet run live.
- **A job keeps one tab** (2026-12-02): the next run's cook closes the done scheduled cooks of
  the job's earlier runs (event `cook_replaced`); found live: three idle `sentry-sweep` cooks in
  acme. Not yet run live.
- **The sous hears of finished cooks** (2026-12-02): once a hand-hired cook has run `kitchen
  done` and its pane is idle, the bus prompts the sous ("Cooks finished their tasks in T: ...",
  one prompt per tenant) to read the summary, check, update the tracker, keep or close the cook;
  ledger v9 `tasks.reported_at` (the upgrade reports each live cook's last finished task once).
  Found live: done cooks hung for hours, nobody told the sous. Not yet run live (reload migrates
  the live ledger to v9: author's call).
- **Verification run after a fix** (2026-12-02): a job's fix cook (`create_task`, or a
  checkup's cook on a bad run) ending `done` makes the bus run the job's command at once,
  marked `verify` (`verify run #N` in the inspector's log). PASS recovers; still bad: no new
  cook, a pass question "fix did not hold". `kitchen jobs verify <job>` (sous, own tenant) or
  `T/JOB` (human, chef). Ledger v10 (`jobs.verify_requested`, `check_runs.verify`); spec: the
  inspector design §8. Not yet run live (reload migrates the live ledger to v10: author's call).
- **Run now shows until the bus takes it** (2026-12-02, canvas `Inspector` prop `run`): NEXT
  `◌ now` / `◌ after`, the button `[◌ requested r]`, a log line and the status line say when
  it starts (tick 10 s, `bus::TICK`); a paused job, tenant or all refuses `run` and `verify`
  (red) instead of the bus dropping the request. Found live: "run now" gave no sign. Not yet
  seen live.
- **A WARN is triaged** (2026-12-02, canvas `Inspector` prop `warn`): a WARN waits for ok
  (the run counts as PASS) or fail (the ladder starts).
  - Who decides: the checkup's cook (brief), else the sous (prompt); after 1 h, the human on
    the pass.
  - The command: `kitchen jobs triage J/C ok|fail --why`.
  - On the board: `o` / `x` (asks why), a TRIAGE section, the ladder's WARN step.
  - No more WARN notification. Ledger v11 `check_state.triage`.
  - Spec `docs/private/specs/2026-12-02-kitchen-warn-triage-design.md`.
  - Found live: `acme/sentry-sweep` WARN on stage noise for three runs, the verdict buried in
    the cook's thread.
  - Not yet run live (reload migrates the live ledger to v11: author's call).
- **The brigade table as in the canvas `Main`** (2026-12-02): caret, glyph and role step in
  with the depth; chip, name, task id and title flow in one column; status, $ and tokens on
  the right (numbers right-aligned); `▸` on a folded node, and tenants without a sous start
  folded; the inspector row's glyph and status follow its worst check (`✕ fail`, `▲ warn`,
  `◆ ok`) and read `14 ok · 1 warn · 0 fail · next 14:00`; the chef row is named after the
  home; chips are padded; scheduled cooks' titles are `scheduled <kind>` (no `⏲`: drawn two
  columns wide, it shifted rows). Not yet seen live (reload is the author's call).
- **A tenant row is its chip** (2026-12-06, canvas `Main`, `Thread`, `Subtasks`, `Cards`):
  one sous per tenant, so the brigade table's tenant row shows only the tenant's chip (`ACM`)
  in the role column, then its summary, and a tenant card's title is its chip alone; no
  `sous` tag, no repeated tenant name. Not yet seen live
  (reload is the author's call).
- **No role word in the brigade table** (2026-12-07, canvas `Main`): a row's name is in its
  role's color (chef violet, cook blue, commis teal, inspector amber; the inspector row is
  named `inspector`), no `cook` / `chef` tag; a tenant's chip is followed by its summary.
  Not yet seen live (reload is the author's call).
- **The task column and column toggles** (2026-12-08, canvas `Main`): the brigade table's
  task id sits in a `TASK` column (in the state color while the agent works or waits); no
  `STATUS` column (the glyph says it); the table view's top bar has `task ctx $ tok`
  segments that hide or show those columns (`Toggles::cols` in `.state/tui.toml`; they replace
  the card style segments there). Not yet seen live (reload is the author's call).
  Since 2026-12-15 (canvas `Settings`, `Main`) the columns are shown or hidden in the board
  settings (`,`: `[x] progress [x] ctx …`, `←→` pick, space flips, ⏎ saves), no longer in
  the top bar. Not yet seen live (no ledger migration; reload is the author's call).
- **Brigade focus** (2026-12-13, canvas `Main` prop `view`): the eye finds what needs the
  author. Spec `docs/private/specs/2026-12-13-kitchen-brigade-focus-design.md`, plan
  `docs/private/plans/2026-12-13-kitchen-brigade-focus.md`.
  - The card view was removed here (`v`, `c`, the `Cards*` artboards); back since
    2026-12-14 for a trial (below).
  - A row that needs the author (own question on the pass not handed to the sous, a blocked
    pane; a check question marks the inspector row) has a red bar and a faint red wash
    (`theme::QUESTION_BG`); calm rows are dim; the chef and tenant rows read a red `● N`.
  - A folded tenant reads its summary (`1 waiting · 2 working · 1 done · 3 idle · ✕ 1 fail ·
    ▲ 1 warn`), progress summed, the largest context (`Model::summary`).
  - Focus (`F`, the top bar's `all │ needs you`, `Toggles::focus`): only what needs the author,
    its ancestors and every tenant.
  - One level as folders: the first row is the level (`▴`), ⏎ or a double click goes up; the
    header line reads the path (`orcha › acme`).
  - `n` / `N` jump to the next / previous row that needs the author.

  No ledger migration. Not yet seen live (reload is the author's call).
- **Tenants in a strip, board settings, cards back** (2026-12-14, canvas `Tenants`,
  `TenantsFull`, `Settings`, `Cards*`): spec
  `docs/private/specs/2026-12-14-kitchen-tenant-strip-design.md`.
  - A third level mode `tenants` (`l` cycles; the levels segments): the chef and every shown
    tenant in one line, `│` between them, a rolled-up dot each (red needs you or waits, amber
    works, blue an unread finish, green `○` a cook rests unaccepted, dim `✓` all accepted or
    none); below only the picked one's tree; `[` / `]` or a click picks (`strip_pick`).
  - Settings (`,`): the strip's style short / full (the title on the chip; new `kitchen.toml`
    tenant field `title`, default the id) and the tenants' order in the brigade
    (`tenant_style`, `tenant_order` in `tui.toml`).
  - The card view is back for a trial (`v`, `c`, the view and card style segments); focus
    filters the table only.
  - Since 2026-12-15 (canvas `Tenants` prop `mark`): only the picked item's chip is filled,
    with a `▀` bar in its color under it; the others are dimmed colored text. Found live: the
    picked tenant was hard to tell.
  - Since 2026-12-15 (later): the bar is `━` under the chip only (`▀` touched the fill and ran
    under the dot: a two-row block); the canvas draws the strip in terminal cells (square,
    one row). Found live: the board looked worse than the canvas.
  - Since 2026-12-27 the strip is tabs (spec, "Tabs"): ` ● name │`, one space either side, a
    divider after the last too; the picked tab is lit whole, its bar a part of the rule under
    the tabs (`┴` under the dividers); two rows a line. Found live: uneven gaps, the bar on a
    row of its own. Later that day: a gap row above the tabs (`╷` over the dividers), three rows a
    line; found live: the tabs stuck to the header. Since 2026-12-28 the picked tab has the same
    `━` above it, in the gap row. Not yet seen live.

  No ledger migration. Not yet seen live (reload is the author's call; `title` goes into the
  live `kitchen.toml` only after the reload: the release refuses unknown fields).
- **Tenant blocks in the brigade** (2026-12-28, canvas `Main`): spec
  `docs/private/specs/2026-12-28-kitchen-tenant-blocks-design.md`, plan
  `docs/private/plans/2026-12-28-kitchen-tenant-blocks.md`. The table's tree and strip modes:
  - a rail in the tenant's color (`VisRow::rail`), an empty line around an open tenant
    (`VisRow::gap`), its row tinted, with its cooks counted by state and `checks …`
    (`Target::Checks`: a click opens the inspector there);
  - cooks by state (`app::arrange`), two or more calm ones under `▸ N at rest`
    (`NodeKey::Rest`, never in `Model::tree`), never the selected one;
  - the inspector row only while it asks; color means state, no role colors but the chef's.

  Found live: tenants and states ran together. Cards and one level keep the plain tree. Not yet
  seen live (no ledger migration; reload is the author's call).
- **Context warnings, plain-text questions, worktree bases** (2026-12-28): spec
  `docs/private/specs/2026-12-28-kitchen-context-questions-bases-design.md`.
  - A cook is warned at 200k and 250k tokens (`bus::context`); the retro gate reads the peak since
    the first task without a retro, not the session's; `kitchen message sous`.
  - A `Stop` hook sends a Claude chef, sous or cook back once when its turn ends with a question in
    plain text (`commands::plain_question`); the chef too, only in its registered session (the
    author's word, later that day). Not for agents other than Claude Code.
  - `wt list` / `gc` compare with the branch a worktree started from too (`worktrees.base`), and
    in a repo with no `origin` with its local main (`git config kitchen.mainBranch`).

  Ledger v25. Not yet seen live (reload migrates the live ledger to v25: author's call; tenants
  need `install-skills` after it, for the hook and the cook skill).
- **The board after a Herdr restart** (2026-12-10): a running board holds `.state/board.lock`;
  `ensure` and `open-board` take the recorded board pane as alive only with that lock (or
  within 60 s of opening it), else close it (unless an agent's) and open a new board. Found
  live: Herdr restored the board's tab as a bare pwsh with the same pane id, and the startup
  `ensure` saw "board already open". Not yet seen live (reload is the author's call).
- **The board as a Herdr agent** (2026-12-10): the board reports itself on its pane as agent
  `kitchen` (`blocked` while questions wait on the pass, else `idle`; on start, on a change,
  each minute), with `resume_argv = ["kitchen", "tui"]` when `kitchen` on `PATH` is its exe, so
  Herdr restarts it after a clean restart; its terminal title `N on the pass` is the sidebar's
  text. `ensure` closes the dead tab of a bus that once ran (Herdr restores it as a bare shell).
  Spec `docs/private/specs/2026-12-10-kitchen-board-agent-design.md`. Run in `kitchen-lab`
  on 2026-12-10 (spike + dev build: `kitchen blocked`, title `2 on the pass` → `1 on the
  pass`). Not yet seen live (reload is the author's call).
  Since 2026-12-11 it reports all agents rolled up: pass or a blocked pane `blocked`, else any
  working `working`, else any unread finish `done`, else `idle`; title `2 on the pass · 3
  working · 1 done`. Not yet seen live.
  Since 2026-12-22 `done` is reported as `idle` (Herdr refuses a reported `done`, so the last
  state stayed). Found live: the board amber with `7 done` and nobody at work. Not yet seen
  live (no ledger migration; reload is the author's call).
- **One finding, one question** (2026-12-10): a sous report whose note matches an open report
  question of another check of the job joins it (`sous nova on security-audit (a, b): ...`);
  `kitchen jobs report <job>` reports all the job's bad checks at once; an ack acks them all;
  the question closes (recovered, check gone, new incident) only once no bad check stands on
  it. The hand prompts and the sous skill say to report a shared cause once. Found live: nova's
  sous reported four `security-audit` checks with one note, four alike questions. Not yet
  seen live (no ledger migration; reload is the author's call; tenants need
  `install-skills`).
- **Tenant groups** (2026-12-09, canvas `Main` prop `groups`): a tenant's `group` (the old
  display tag) gets a segment in the brigade tab's top bar; a click or `g` then `1`…`9` hides
  the group's tenants from the brigade only (pass, history, inspector, totals keep them), `g0`
  shows all; kept in `.state/tui.toml` (`hidden_groups`). Spec
  `docs/private/specs/2026-12-09-kitchen-groups-design.md`, plan
  `docs/private/plans/2026-12-09-kitchen-groups.md`. Not yet seen live (no ledger
  migration; reload is the author's call; the live `kitchen.toml` already has three groups).
- **The sous declines an assignment** (2026-12-07): `kitchen decline --task ID --why` (sous
  only) removes the task's open assignments (event `assign_declined`); a check's `fix-<job>`
  goes to the author as the sous's report on the job's handed check (the inspector reads
  `sous asks`, options ack / run now), any other task to the chef. No ledger migration. Found
  live: nova's sous left `fix-sentry-sweep` (a kitchen bug) unhired, the inspector read
  `→ sous` for hours. Not yet run live (tenants need `install-skills` for the sous skill).
- **The sous proposes a cook** (2026-12-09): a task the author gives a sous in chat is done
  by the sous if it takes minutes; otherwise `kitchen propose --task --title --why` puts a
  `proposal` question on the pass (hire a cook → a `human` assignment / do it yourself / not
  needed / text), carried out by kitchen. No ledger migration (the proposal sits in the
  question's `raw`). Spec `docs/private/specs/2026-12-09-kitchen-propose-design.md`.
  Found live: acme's sous could not staff a task given in chat. Not yet run live (tenants
  need `install-skills`; reload is the author's call).
  Since 2026-12-11 a proposal may carry an existing thread (`--session --short [--ref]`,
  the sous's own tenant only): "hire" assigns it as `assign --session`. Found live: acme's
  sous could not bring back a cook. Not yet run live.
- **Cook names, task steps, questions through the dialog** (2026-12-10, canvas `Main`,
  `Subtasks`): a cook is named `<task number> <short>` (`spawn --ref --short`; the name follows
  the task on `--to`; `kitchen rename`); step templates in `kitchen.toml` (`step_templates`,
  none shipped), picked at hire (`--steps`), kept by the cook (`kitchen steps`), required ones
  gate `kitchen done` (exit 5); one `PROGRESS` column (tracker subtasks, else steps) replaces
  `TASK`; a `steps` tab beside the thread; the subtasks script gets the ref; sous and chef
  skills ask only through `AskUserQuestion`. Ledger v15. Spec
  `docs/private/specs/2026-12-10-kitchen-names-and-steps-design.md`. Lab run
  `docs/private/acceptance/2026-12-10-names-steps-lab.md`. Live since 2026-12-10:
  - ledger v15;
  - skills installed;
  - templates in the live `kitchen.toml`;
  - hand-hired cooks renamed.

  Not yet seen: a real sous and cook using them (history §8 item 0).
  Since 2026-12-16 (canvas `Subtasks` `bounty`, `listly`; spec §5.2a) a template step may be
  `split = true`, the work itself: `steps start|done` refuse it until the cook runs `kitchen
  steps split N "a" "b" …` (at least two); its own steps take its place under a `▾ <title> 1 of
  3` line, and the progress counts them. Ledger v19 (`steps.split`, `steps.grp`). Found live:
  ACME-3794 sat at `[~] 1 make the changes`, 0/4, for an hour of work. Not yet seen live
  (reload migrates the live ledger to v19: author's call; tenants need `install-skills`; `split`
  goes into the live templates).
- **Drafts in the input box** (2026-12-12, canvas `Thread` prop `input = draft kept`): Esc
  keeps a box's text as a draft for its addressee, `i` (or the same box) brings it back; a
  failed send comes back as one; the thread box shows it dim behind `✎`, the agent's row `✎`.
  Spec: the input box design, "Drafts". Found live: a question on the pass while writing to an
  agent, and Esc lost the text. Not yet seen live (no ledger migration; reload is the
  author's call).
  Since 2026-12-20 drafts, stashes and the open box's text outlive a reload
  (`.state/drafts.json`, `tui::drafts`). Not yet seen live (reload is the author's call).
  Since 2026-12-15 Ctrl+S stashes a box's text (`⇣ stashed` on its border) so another reply
  goes first; the next send brings it back (spec: the input box design, "Stash"; canvas
  `Thread` prop `input = typing + stash`). Not yet seen live: whether Ctrl+S reaches the board through Herdr.
- **An image in the input box, incoming turns on a background** (2026-12-12, canvas `Thread`
  prop `input = typing + image`): Ctrl+V / Alt+V / an empty paste in a message box sends
  `alt+v` to the agent's pane (`ctrl+v` through Herdr does nothing), Claude Code attaches the
  clipboard's image as `[Image #N]`, the box counts it (`▣ 1 image in the agent's prompt`); ⏎
  sends the text after it or the image alone. Incoming turns are drawn on the canvas's
  background (`you` `#2a2c3d`, others `#24263a`). Since 2026-12-15 an incoming turn has a `▌`
  in the sender's color down its left edge, yours on `#2c3050`, and two in a row an empty line
  between them. Found live: the author's words hard to tell from the agent's. Spec
  `docs/private/specs/2026-12-12-kitchen-image-paste-design.md`, plan
  `docs/private/plans/2026-12-12-kitchen-image-paste.md`, lab test `lab_image_paste`
  (`docs/private/acceptance/2026-12-12-image-paste-lab.md`). Not yet seen live: whether the author's
  terminal delivers Ctrl+V with an image-only clipboard to the board (no ledger migration;
  reload is the author's call).
  Since 2026-12-15 the answer box (`i` on the pass), the assign box (`A`) and a plan comment
  take an image too: the board saves it to `<state>/images/` and the text carries `[image:
  <path>]` (spec above, "An image in an answer…"; canvas `Pass` prop `image`; lab test
  `lab_image_path_in_a_dialog_answer`). Not yet seen live.
  Since 2026-12-16 every box (the message and chef boxes too) does the same: no more `alt+v`
  into the agent's pane (live it read "no image in the clipboard"), every border names `alt+v
  image` (Ctrl+V the terminal keeps for its own paste); saved images kept 7 days, pruned on
  each save and by the bus hourly (spec above, "One way for every box"). Not yet seen live.
- **The session is named as its tab** (2026-12-12): every launch passes Claude `--name
  <name>@<tenant>`; a resting agent whose session is named otherwise (renamed cook, handoff,
  started before) gets `/rename` from the bus. Spec: the names design §4. Lab test
  `lab_rename_a_resting_session`. Found live: cooks had no name in Claude's prompt box,
  `/resume` and the terminal title. Not yet seen live (no ledger migration; reload is the
  author's call; the first bus tick after the reload renames every live resting agent).
- **Context in the brigade** (2026-12-07, canvas `Main`): a `CTX` column, `▰▱▱▱▱▱ 112k` per
  agent; the bar spans half the 1M window, amber from 15 % of it, red from 25 %
  (`theme::ctx_*`); the cards' `ctx` bar the same (was 200k, the retro threshold). Not yet
  seen live (reload is the author's call).
- **A run in progress shows** (2026-12-07, canvas `Inspector` prop `run = started`): a job row
  whose run is at its script or cook reads `● running` and `in work · ✕ fail` (the last bad
  verdict) in blue; the detail opens with `● run #N running since HH:MM · cook #C at work · the
  last verdict FAIL stays until it ends`, and LAST RUNS ends with the run's blue cell. Found
  live: nova `partner-applications` read `FAIL · notify` while its new cook worked. Not yet seen
  live (reload is the author's call).
- **A check question shows its run** (2026-12-07, canvas `Pass` prop `run`): an escalation or
  a sous report on the pass shows its job's newest run since it was asked (requested, running,
  or its verdict with the check's message) under its text, a glyph on its queue row, and the
  run-now option reads `◌ requested` / `● running`. Found live: "run the check now" on acme
  `emergency-channel` FAILed again (new alerts) and the pass gave no sign. Not yet seen live
  (no ledger migration; reload is the author's call).
- **A multi-question dialog's next tab** (2026-12-07): an answer that leaves the pane blocked
  on another dialog (AskUserQuestion's next tab) arrived; the next tab's question goes on the
  pass instead of the answered one coming back (`bus::next_question`); the parser reads the
  tab bar. Found live: acme estates. Not yet seen live (reload is the author's call).
- **Claude Code 2.1.339's dialog** (2026-12-08): the parser reads its `Ask · Title` header,
  the tab bar `Ask  a ✔   b   Submit`, the question behind `│` wrapped over lines, and the
  Submit step (a pass question `Submit answers?` with the answers). Found live: a nova question
  on the pass with its last line as the title and the header in the body; acme ups's answered
  tab revived while the pane showed Submit. Screens taken in `kitchen-lab`. Not yet seen live
  (reload is the author's call).
- **A lower-case dialog footer** (2026-12-10): a later Claude Code writes `enter to select ·
  esc to cancel`; the parser matches the footer in any case. Found live: acme crowdsec's
  `Ask · Prod SSH` on the pass with its last line as the title, the header in the body and
  each description glued to its option. Not yet seen live (reload is the author's call).
- **The pass as in the canvas, the question's own lines** (2026-12-22, canvas `Pass`): the
  parser keeps an agent's line breaks (a list, a paragraph) and joins only the lines the pane
  wrapped (`dialog::unwrap_lines`: the next word had no room); under a tab bar the first line
  is the title. The pass draws cards, the question in a red frame, the terminal above the
  dialog (`dialog::above_dialog`), options and buttons as frames (`Target::PassKey`); short of
  rows it gives way in steps (`view::pass::Fit`), an option always stays. `DialogOps::still`
  compares the whole text but for white space. Found live: a letter with a bullet list read as
  one paragraph. Not yet seen live (no ledger migration; a question already open keeps its
  joined text; reload is the author's call).
  Since 2026-12-26 the whole visible screen is read (`bus::CAPTURE_LINES`), not its last 30
  lines: a long question pushed the `Ask · Title` header out of them. Found live: a cook's
  letter draft on the pass as "not a dialog". A dialog taller than its pane is still raw. Not
  yet seen live (no ledger migration; a raw question still open is read again by the bus's
  tick; reload is the author's call).
- **Several answers to one question** (2026-12-15, canvas `Pass` prop `multi`): a multiSelect
  `AskUserQuestion` (`[ ]` rows, `space to toggle`, an unnumbered `Submit` / `Next` row) is a
  `multi` question (`☑` on the pass; stored as `dialog` with `raw = "multi-select"`, no
  ledger migration). On the board 1-9 or a click toggles on the board only, `i` adds a text,
  ⏎ sends; `kitchen answer Q --option N --option M [--text …]` toggles what differs on the
  screen (300 ms between keys), types the text, goes down to Submit and presses Enter only
  there. Found live: market's cook asked which old bugs to file; a click toggled the first row
  and the question came back 10 s later. Lab tests `lab_multi_select_answer`,
  `lab_multi_select_tab_answer`. Not yet seen live (reload is the author's call; tenants need
  `install-skills` for the sous skill).
- **A typed answer reaches the dialog** (2026-12-10): `kitchen answer --text` (the pass's `i`)
  waits 500 ms between the text and Enter: Claude Code took an Enter right behind a long text
  for part of a paste and put a new line in the field, so the answer never left. The parser
  reads a dialog whose text field holds such a draft (footer `enter to submit`): the draft is
  the free-text option, shown as `✎ typed, not sent: …`; an option is answered with `up`
  then its digit, a text clears the draft (`ctrl+u`) and types in place. Found live: nova
  secaudit's answer stuck as option 3, a click typed `3` into it. Lab test
  `lab_text_answer_and_a_draft_in_the_field`. Not yet seen live (reload is the author's call).
  Since 2026-12-25 the 500 ms start once the text is on the screen (`answer::settle_typed`, at
  most 3 s: Claude Code may draw its first long text later than that); an Enter that became a
  new line all the same (`Dialog::draft_breaks`) is pressed again, at most 3 times in all; and
  an answer left in the field is undelivered, no longer "moved on" with a new question. Found
  live: a cook's third tab back on the pass with the answer as `✎ typed, not sent`. Not yet
  seen live (no ledger migration; reload is the author's call).
- **The pass's queue keeps its cards** (2026-12-28): a queue taller than the screen scrolls after
  the selection (`App::pass_top`, `view::pass::first_card`), `↑ N more` / `↓ N more` count the
  rest; it used to turn whole into two plain lines an item, back and forth with one line more or
  less. Found live at 13 questions. Not yet seen live (no ledger migration; reload is the
  author's call).
- **The wheel scrolls the brigade, not its selection** (2026-12-26): the table and the cards
  keep their own scroll position (`App::brigade_top`); the selected row may leave the screen
  until a key or another selection (`App::brigade_follows`). On the pass, history and the
  inspector the wheel still moves the selection. Not yet seen live (no ledger migration; reload
  is the author's call).
- **A tenant's chip keeps its color under the mouse** (2026-12-25): the hover light on the pass
  leaves the chip's cells alone (`view::light_hover`). Found live. Not yet seen live (reload is
  the author's call).
- **Tables in the thread** (2026-12-10, canvas `ThreadText`, sous acme's last turn): a markdown
  table is drawn as Claude Code draws it, a grid in guide lines with a rule under every row,
  columns as wide as their text, the header centered; too wide, the widest column gives way
  and its cells wrap; with no room for a column each, the lines are cut (as before). Found
  live: sous beacon's table of checks raw on the board. Not yet seen live (reload is the
  author's call).
- **Quotes and copying in the thread** (2026-12-15): a `> quote` is drawn as Claude Code
  draws it, italic behind a guide bar (was raw `>`); a double click on a turn copies its text
  as written to the clipboard (`Act::Copy`, `clipboard::set_text`; the board holds the mouse,
  so the terminal could not select it). Found live: harbor's sous's letter draft. Not yet
  seen live (no ledger migration; reload is the author's call).
  Since 2026-12-17 `y` (any tab) hands the mouse to the terminal, so Herdr selects and copies
  any text on the board (the pass's question too); the status line reads `select: …`, `y` /
  Esc brings clicks back. Found live: a pass question could not be copied. Not yet seen live.
- **A message typed while the agent works shows in the thread** (2026-12-20): Claude Code
  logs it as an `attachment` of type `queued_command` (`commandMode = "prompt"`), never as a
  user turn; the thread reads it as an incoming turn (`task-notification` ones stay hidden).
  Found live: market MRK-570's thread lacked the author's message typed in the pane. Not yet seen
  live (no ledger migration; reload is the author's call).
- **The board draws only on a change** (2026-12-17): a key, the mouse, a resize, a new model
  or a worker's answer redraws, no longer every 100 ms; a turn's markdown is rendered once per
  text and width (`markdown::render_cached`), and only the rows on screen are built. A
  500-turn thread: 65 ms a frame → 3.5 ms (`bench_thread_draw`, ignored). Found live: the
  board used ~10 % of a core idle. The model's reload (~9 ms a second on the live ledger) is
  left as it is. Not yet seen live (reload is the author's call).
- **The board paints whole and echoes at once** (2026-12-31): a frame is one write inside a
  synchronized update (`tui::screen`; it left in 1 KB pieces and Herdr showed the parts), and a
  letter typed into a box is drawn before the 10 ms wait for the rest of a paste (`burst::read`;
  a paste takes the letter back); keys no paste is made of are not waited after. In
  `kitchen-lab`, eight panes redrawing: a tab switch complete in 50 ms → 30 ms, painted in 2+
  steps 49 of 50 → 0; with the patched Herdr `kitchen2` 20 ms, a typed letter 18 ms. Found live:
  the board was seen painting. Not yet seen live (no ledger migration; reload is the author's
  call).
- **A click leaves the open box** (2027-01-01): a click outside it keeps the text as a draft (the
  filter goes on filtering) and does its own thing at once; in the box (`Target::OpenBox`) it does
  nothing. The board keeps the mouse while a box is open, so the wheel scrolls there too and text
  is selected only after `y`. Found live: clicks seemed dead while a box had the focus. Not yet
  seen live (no ledger migration; reload is the author's call).
- **The pass on a phone** (2027-01-02, canvas `Phone`; user page `docs/phone.md`): `[phone]` in
  `kitchen.toml` (`login`, `port` 8790) makes the bus serve one page on 127.0.0.1
  (`src/phone/`, `tiny_http`); `tailscale serve` brings it to the author's phone. Spec and plan
  `docs/private/specs/2027-01-02-kitchen-phone-design.md`.
  - Access: the header `Tailscale-User-Login` must be `login`, `Host` a tailnet or local name, and a
    decision needs the page's own header `X-Kitchen`.
  - The list is the board's model, a decision the board's `execute` (`phone::items`). It names the
    question's `rev`: a changed question refuses it. Held 5 s on the computer for `Undo`
    (`phone::queue`).
  - To look at it: the ignored test `phone_demo` serves sample questions on 127.0.0.1:8971.

  Not yet: a real phone, `tailscale serve`, notifications. No ledger migration. Not yet live
  (reload and `tailscale serve` are the author's call; `[phone]` goes into the live `kitchen.toml`
  only after the reload).
- **Accepted cooks close by themselves** (2026-12-26): the bus closes a hand-hired cook
  `close_accepted` (4h; `off`) after its acceptance, unless its pane works or is focused, or a
  question, notice, message, draft or task waits on it (`bus::closing`); `kitchen accept --keep
  "why"` keeps it (shown in `kitchen status`). A cook done for 4 h and not accepted: one reminder
  to the sous. Ledger v24 (`tasks.keep`, `tasks.accept_reminded_at`). Spec
  `docs/private/specs/2026-12-26-kitchen-close-accepted-design.md`. Found live: 5 of 17 cooks
  accepted and still open. Next, canvas first: the kept mark on the board, "bring the cook back"
  in the history. Live since 2026-12-27: 21 cooks closed in the first hours.
  Since 2026-12-28 a cook that worked again after its acceptance is told to the sous anew once it
  rests (`Ledger::lift_acceptance` clears `reported_at`); the 4 h reminder counts from when the
  sous was last told. Found live: such cooks stayed open for about 8 h. Not yet seen live (no
  ledger migration; reload is the author's call; tenants need `install-skills`).
- **A sous in a dialog hears of finished cooks after it** (2026-12-26): the "Cooks finished"
  prompt waits while the sous's pane is blocked; it used to be sent and refused every tick. Found
  live: 5767 refused `agent.prompt` in a day. Not yet seen live (no ledger migration of its own;
  reload is the author's call).
- **Repeated reads use indexes** (2026-12-26): the board's reload (each second) and the bus's
  tick read questions, tasks and prompt events through indexes, not from end to end; ledger v23
  (indexes only). Tests `a_refresh_reads_no_history_table_whole`,
  `a_tick_reads_no_history_table_whole` (`Ledger::full_scans`); `bench_refresh` (ignored) runs on
  a copy of a ledger. Found live: the board read ~12 MB/s from the ledger. Not yet seen live
  (reload migrates the live ledger to v23: author's call).
- **A failed tick does not end the bus** (2026-12-21): an error of the bus's tick (the ledger
  held past the 5 s busy timeout by another process: `database is locked`) is logged (`tick:
  …`) and the next tick tries again; it used to end the bus. Found live: the bus died at
  12:00, four agents blocked in Herdr, none on the pass. Test
  `a_locked_ledger_does_not_stop_the_bus`. Not yet seen live (reload is the author's call).
- **A raw question is read again** (2026-12-21): Herdr may report a pane blocked before Claude
  Code has drawn its dialog, so the screen read then is no dialog and the pass says "not a
  dialog". While the pane stays blocked the bus reads the screen each tick and, once it shows
  a dialog, the same question gets its text and options (`Ledger::requestion`, event
  `question_reread`; age, owner and snooze kept). Found live: market MRK-585's `Ask · Upload`
  on the pass as `⏵⏵ bypass permissions on …`. Test
  `a_raw_question_becomes_the_dialog_drawn_after_it`. Not yet seen live (no ledger migration;
  reload is the author's call).
  Since 2026-12-22 the tick really reads it (`bus::reread_raw`; only a reconnect did), and a
  pane turning blocked brings the tick forward to `bus::SETTLE`. Found live: market's sous
  read "not a dialog" for 14 minutes. Not yet seen live.
- **A question whose dialog moved on is replaced** (2026-12-26): while a pane stays blocked, the
  bus's tick compares its screen with the agent's open question; another dialog there (the same
  on two reads) closes the question (`dialog_changed`) and goes on the pass
  (`bus::replace_moved_on`). Found live: a cook's four-tab dialog; the first tab's answer came
  back undelivered, the dialog was on its second tab, then its third, and the pass kept the
  first. Why that answer took over 10 s is not known. Not yet seen live (no ledger migration;
  reload is the author's call).
- **A tab's answer returns at once** (2026-12-22): after an answer the wait for the pane is cut
  into 200 ms steps with the screen read between them (`answer::wait_taken`); the dialog's next
  tab, the same on two reads, ends it. It used to wait the whole 10 s, and the board's one
  worker held every later click behind it. Not yet seen live (no ledger migration; reload is
  the author's call).
  Since 2026-12-23 the Submit step after the last tab is pressed by kitchen
  (`answer::submit_answers`), only when the tab bar shows every tab answered
  (`Dialog::ready_to_submit`); else it goes on the pass as before. Not yet seen live.
- **The send button of a multi question is filled** (2026-12-23, canvas `Pass`): cream once
  something is checked, a plain button at `Send 0 checked`. Found live: the author did not see
  it at once. Not yet seen live (no ledger migration; reload is the author's call).
  Since 2026-12-24 the fill stays inside a rounded cream frame, as large as its neighbours' (a
  notice's `Got it` too). Found live: a square block among rounded buttons. Not yet seen live.
- **An answer on the pass takes line breaks** (2026-12-24; spec: the input box design, "New
  line"): Shift+Enter (Herdr 0.9.5 passes it), Alt+Enter, Ctrl+J; every box but assign. The
  lines go into Claude's dialog whole (seen in `kitchen-lab`), to other agents joined. Found
  live: Shift+Enter made a space. Not yet seen live on the board (no ledger migration; reload
  is the author's call).
- **Notices** (2026-12-23, canvas `PassNotice`): `kitchen notice` puts information in front of the
  author and tells its sender when it was read or answered (`notice read` / `answer`, human only;
  through `outbox`; a closed sender's sous hears instead). `notice list [--unread]`, `UNREAD
  NOTICES` in `kitchen status`, `notice_remind` (4h). Ledger v22 `notices`. Spec
  `docs/private/specs/2026-12-23-kitchen-notice-design.md`. Since 2026-12-24 on the board
  (`view::notice`, `Model::pass_items`: overdue ones, questions, the others newest first; the tab
  reads `the pass 3 ◇2`) and in the skills: the sous posts one after a chat request, the chef lists
  the unread ones at day start. Not yet run live (reload migrates the live ledger to v22: author's
  call; tenants need `install-skills`).
  Since 2027-01-01 every notice takes words (`i` or a click on `write back`), one without options
  too; it used to have only its button. Not yet seen live (no ledger migration; reload is the
  author's call).
- **Orders** (2026-12-30, canvas `Orders`): what the author asks a sous for in chat, on a tab of its
  own until the author closes it. Spec `docs/private/specs/2026-12-30-kitchen-orders-design.md`,
  plan `docs/private/plans/2026-12-30-kitchen-orders.md`.
  - The sous writes them (`kitchen order add / set / plan / part / ready / tasked`); only the
    author closes one, sends it to the tracker (`to-task`) or takes that back.
  - The answer is a notice on the pass too (`notices.order_id`): reading it closes the order, a
    text sends it back to work.
  - A big order's plan: a part is done once the sous accepts its task.
  - No news for `order_remind` (4h; a day while waiting on others): one reminder (`bus::orders`).
  - The board: `tui::orders` (rows, keys), `view::orders`; `v` list / cards, `d` details right /
    below.
  - Not now, the author's word: asking a sous that wrote nothing down after a chat message.

  Ledger v26 (`orders`, `order_parts`, `order_log`). Not yet seen live (reload migrates the live
  ledger to v26: author's call; tenants need `install-skills`; `order_remind` goes into the live
  `kitchen.toml` only after the reload).
  Since 2026-12-31 the picked order and the two switches look as in the canvas: below, three
  columns (words, plan and log, a column of buttons from 120 columns on); the switches are
  rounded frames on the strip's own three rows. Test `orders_shots` (ignored) writes
  `target/orders-*.svg` to look at. Found live: the panel was plain text, the buttons in a row.
  Not yet seen live (no ledger migration; reload is the author's call).
- **Cooks that hang** (2026-12-30): spec
  `docs/private/specs/2026-12-26-kitchen-close-accepted-design.md`, items 6-8.
  - `close_accepted` closes a scheduled cook too, counted from the end of its run, and a cook at
    rest whose task another cook took over (`Ledger::ended_scheduled`, `taken_over`).
  - A cook at rest for 1 h with its task open and nothing waiting: its sous is told once a rest
    (`Ledger::stalled`).
  - `install-skills` tells a running sous or chef to read its changed skill (`setup::reread`); a
    question answered at once is an order too (the sous skill).

  Found live: scheduled cooks idle for hours, cooks that handed over at 200k "in progress" for a
  day, no order written in three hours. Ledger v27 (`agents.rest_since`, `rest_told_at`). Not yet
  seen live (reload migrates the live ledger to v27: author's call).
- **Standing permissions** (2026-12-31): `allow = ["hire", "server-read", "ship",
  "server-write"]` in `[defaults]` or a tenant (`src/allow.rs`; default none): what agents do
  without a question on the pass. Spec
  `docs/private/specs/2026-12-31-kitchen-standing-permissions-design.md`, plan
  `docs/private/plans/2026-12-31-kitchen-standing-permissions.md`.
  - `hire`: `kitchen propose` assigns at once in `command` autonomy (`propose --ask`: on the pass
    all the same, for the sous's own idea); the others are words in the cook's brief and in
    `kitchen status`.
  - Every brief: access is one question a task. `SETUP.md` step 4 asks for the list, with each
    item's risk and numbers.

  Found live: 2578 questions in ten days, a third of them hires, server access and merges, approved
  as proposed 79-97 % of the time. No ledger migration. Not yet seen live (reload is the author's
  call; tenants need `install-skills`; `allow` goes into the live `kitchen.toml` only after the
  reload).
- **Cook profiles, their trial, context sizes** (2027-01-01): spec
  `docs/private/specs/2027-01-01-kitchen-cook-profiles-design.md`, plan
  `docs/private/plans/2027-01-01-kitchen-cook-profiles.md`.
  - `[defaults.profiles.<name>]` (a tenant's replaces it by name): `when`, `args` after the cook's
    command, `rules` for the brief, `agent`, `trial`. The sous hires with `spawn --profile lean`;
    `full` is built in and the default. Kept on wake and `--to`; scheduled cooks are `full`.
  - `trial = "7d"`: every other cook asked for with the profile starts as `full`, per tenant (the
    control group); after the period the bus puts the comparison on the pass as a notice from the
    chef (`bus::trials`, `profiles::report`; 15 ended tasks a group, at most four periods).
    `kitchen profiles` prints it at any time.
  - `ctx_warn_k` (default `[300, 350]`, was fixed at 200 and 250) and the retro from 300k.
  - Lab test `lab_cook_profiles` (`docs/private/acceptance/2027-01-01-cook-profiles-lab.md`): first
    turn 47.8k full, 37.7k lean. A lean settings file with `bypassPermissions` needs
    `skipDangerousModePermissionPrompt`, else the cook stops at the warning.

  Ledger v28 (`agents.profile`, `profile_asked`, `trials`). Live since 2027-01-01 with a `lean`
  profile on a 7-day trial; no lean cook hired yet.
- **A cook hears that its background commands died** (2027-01-01): a restarted Claude session notes
  them in its transcript but starts no turn. The bus reads that note (`transcript::Lost`, until the
  next assistant turn) and writes to a resting cook with an open task (`bus::lost`), whoever
  restarted the session. Lab test `lab_lost_background_command` (a plain `claude --resume`). Found
  live: two cooks waited an hour for a dead test run. Installed live on 2027-01-01, not yet seen
  at work there.
- **A decision on its way shows** (2026-12-23, canvas `Pass` prop `sent`): from the click
  until its outcome a cream `◌ sending to cook X…` frame with what was sent replaces the
  options, the answer line and the buttons (beside the thread too), the queue card's dot is
  `◌`; a second decision on the same question is not sent. The ledger closes an answered
  question at once, so the board keeps its row (`App::hold_sent`) until a model loaded after
  the act ended (`Done::Settled`); then it goes (the selection moves to the same agent's next
  question) or its options come back. Found live: a clicked option hung there with only
  `sending…` in the status line. Not yet seen live (no ledger migration; reload is the
  author's call).
- **A pane at rest brings the bus's tick forward** (2026-12-17): a managed pane's status
  turning idle or done moves the next tick to within `bus::SETTLE` (1 s), so a finished
  cook's report to the sous, a queued message and a handoff go out within about a second,
  not within up to 10 s. Not yet seen live (reload is the author's call).
  Since 2026-12-17 (later) `kitchen jobs run` / `verify` (the board's run now, a pass
  option) touch `.state/bus.wake`; the bus looks for it every 250 ms and ticks at once, so a
  requested run starts within a second. The texts still say "within 10s" (the bound without a
  bus to wake). Not yet seen live.
- **A thread opens from its transcript's tail** (2026-12-17): the first read of an agent's
  thread parses a window at the file's end (4 MB, growing fourfold until it holds the 500
  lines kept), not the whole transcript (they reach 150 MB). A 157 MB transcript: 636 ms →
  139 ms. Not yet seen live (reload is the author's call).
- **The board keeps its screen** (2026-12-08): log lines of code the board runs (answering a
  question runs `bus::next_question`) go to `.state/board.log` (`src/logline.rs`), not over
  the TUI. Found live: `pass: agent #63 moved on …` left debris in the pass. The brigade
  table's $ column is green, as in the canvas `Main` (was white). Not yet seen live (reload
  is the author's call).
- **State colors as in Herdr** (2026-12-08, canvas `Legend`, `Main`, `Cards`, `Thread`,
  `Subtasks`, `History`, `Inspector`, `Pass`): working (and a run in progress, a task `in
  progress`) amber, waiting red, done blue, idle green; a `scheduled` task cream
  (`theme::WORKING`, `DONE`, `IDLE`, `QUEUED`). Found live: kitchen's blue meant working,
  Herdr's means done. Not yet seen live (reload is the author's call).
- **Unread finishes** (2026-12-15, canvas `Main`, `Legend`): an agent with a finished turn the
  author has not seen reads a blue `●` (`Disp::Unread`, over `○` / `✓`, under working, waiting,
  failed), its row not dim, a folded tenant `N unread`, the strip's blue from the same. Herdr's
  sidebar keeps its `done` badge per client, out of the API's reach (the API read `idle` for a
  pane the sidebar showed `done`), so the board keeps its own record (`tui::seen`,
  `.state/seen.json`): per pane the newest `completion_seq` (snapshot `agents`) seen. A pane met
  first counts as seen; the pane focused in Herdr (`focused_pane_id`) is seen; a thread shown on
  the board while the board has Herdr's focus is seen, and Herdr's sidebar is told. Found live:
  acme ACME-3770 blue in Herdr, `○` on the board.
  Since 2027-01-01 it is told by `pane.mark_seen` (pane, `completion_seq`), a request of our
  patched Herdr (`kitchen3` on): the focus stays. A Herdr without it (the official build) answers
  with an error, and the board focuses the agent's pane for 150 ms and back, as before
  (`seen::see_on_board`). Lab test `lab_mark_seen_clears_the_sidebar`. Installed live on
  2027-01-01; works from the next Herdr start (until then its server is `kitchen2`).
- **A message to an agent in a dialog waits** (2026-12-15, canvas `Main`): Herdr refuses a
  prompt to a blocked pane (`agent_blocked`), so the board's message (`i`) and the sous's
  notice of an assignment (`A`, `kitchen assign`) go to a queue (`Ctx::prompt_or_queue`,
  ledger v18 `outbox`) when the pane is blocked, Herdr refuses it as blocked, or an earlier
  one still waits; the bus sends them oldest first once the pane leaves the dialog
  (`bus::deliver_queued`; a closed agent's are dropped), logged as the sender's prompt; the
  agent's row reads `✉ N`. Found live: acme's sous waited on the pass, `A` said nothing and
  the note was lost. Also: a paste on Ctrl+Ins / Shift+Ins keeps its line breaks (Windows
  Terminal lets the key into the paste's burst, `tui::burst`); a burst with Enter read as
  keys logs its other key codes to `board.log`. Not yet seen live (reload migrates the live
  ledger to v18: author's call).
  Since 2026-12-22 the human's answers on the pass for a sous in a dialog queue the same way:
  a check handed to it or free text, a proposal's answer, "let sous decide", a plan's decision
  (`Delivery::sous_note`). Found live: "hand to the sous" on a check whose sous had its own
  question on the pass said `agent_blocked`. Not yet seen live (no ledger migration; reload is
  the author's call).
- **Finished commis leave the brigade** (2026-12-11): only live commis are drawn under their
  cook; a finished one's tokens stay in the cook's tree tokens. Found live: five `✓
  general-purpose` rows under acme ACME-3666. Not yet seen live (reload is the author's call).
- **A done cook at work again** (2026-12-11): a cook whose task is `done` but whose pane
  Herdr reports `working` (resumed, or given more in chat) shows working, `blocked` or a
  waiting question shows waiting; `✓` only while the pane rests (`tui::model::disp_of`).
  Found live: acme `stock-flip`, resumed, read `✓` while it and its subagents worked.
  Not yet seen live (reload is the author's call).
- **The sous accepts a done task** (2026-12-11, canvas `Legend`): a cook's `kitchen done` is
  its word; the board shows `✓` only once the sous runs `kitchen accept --task ID` (checked,
  tracker updated, nothing left open; refused while the cook works), else the cook rests `○`.
  Work on the cook's pane after acceptance lifts it (bus, event `acceptance_lifted`); a second
  `kitchen done` hands the task in again (the sous hears of it anew). Scheduled cooks need no
  acceptance. `kitchen status` reads `[task done, not accepted]`. Ledger v16
  `tasks.accepted_at` (live done cooks show `○` until accepted). Found live: acme ACME-3656
  said done after 3 min, then worked for hours in chat, `✓`. Not yet seen live (reload
  migrates the live ledger to v16: author's call; tenants need `install-skills`).
  Since 2026-12-22 the sous compares every item of the summary with the original request
  before it accepts; a promised message neither sent nor on the pass holds acceptance (the
  "Cooks finished" prompt and the sous skill). Found live: a task accepted with two promised
  messages left as tracker comments. Not yet seen live (reload is the author's call; tenants
  need `install-skills`).
  Since 2026-12-13 what holds acceptance on the human (a UI check, a decision) goes to the
  pass through `AskUserQuestion` (the "Cooks finished" prompt and the sous skill). Found
  live: market's sous held MRK-529 for a button check it asked for in its chat only. Not yet
  seen live (tenants need `install-skills`).
  Since 2026-12-25 an agent's own chat answer that waits for the human (a draft before "send",
  a choice, a go-ahead) goes to the pass in the same turn (the sous and cook skills). Found
  live: a sous's draft waited a day in its chat, scrolled away by kitchen's prompts. Not yet
  seen live (reload is the author's call; tenants need `install-skills`).
- **A link or text instead of a task id** (2026-12-12): `kitchen assign` (the board's `A`,
  the chef) records a link, a phrase or a bare number with no `task_prefix` as task
  `intake-N`; the sous finds out what it is, makes a tracker task and hires with `--ref
  <NEW-ID>` (`spawn` refuses `intake-*` without one). A bare number with the tenant's new
  `task_prefix = "ACME"` becomes `ACME-123`. Spec
  `docs/private/specs/2026-12-12-kitchen-intake-design.md`. Found live: a Slack URL
  became nova's task id and cook name. Not yet seen live (no ledger migration; reload is the
  author's call; tenants need `install-skills`; `task_prefix` goes into the live
  `kitchen.toml` only after the reload: the release refuses unknown fields).
- **Model and effort in the brigade** (2026-12-12, canvas `Main`): a `MODEL` column, `opus 5.5
  xhigh`, from the newest assistant turn of the agent's transcript (`message.model`, `effort`;
  a live commis's from `<session>/subagents/agent-<id>.jsonl`), sampled by the bus; xhigh and
  max amber; the model alone under 100 columns; `—` before the first turn; the top bar's
  `model` segment hides it. Ledger v17 `agents.model`, `agents.effort`. Not yet seen live
  (reload migrates the live ledger to v17: author's call).
- **Subtasks in the cards** (2026-12-02, canvas `Cards`): a cook's line inside the tenant card
  carries its subtask bar (`├ ● seo HRB-705 ▰▰▰▰▱▱ 7/12 $18.40`), a cook card in one-level mode
  a `subtasks ▰▰▰▰▱▱ 7/12` line. The canvas now follows the board (chef line, sous subtitle,
  three-letter badges). Not yet seen live.
- **The thread's text as written** (2026-12-01, canvas `ThreadText`): a turn keeps its lines
  and its markdown is drawn (`src/tui/markdown.rs`); runs of tool calls fold to one line, a
  click unfolds one, `f` all. Not yet seen live (reload is the author's call).
- **Inspector fold, filter and summary** (2026-12-04, canvas `Inspector` prop `view`): a job
  whose checks all pass starts folded (`▸ web  9 checks`, `Space` opens); a bar of verdicts
  and counts under the tenant line; `f` / `[all] [problems]` shows only what needs a look.
  Spec: the inspector design §11. Not yet seen live (reload is the author's call).
- **Inspector tree of all tenants** (2026-12-04, canvas `Inspector` prop `mode`): `t` / the top
  bar's `by tenant | tree` shows every tenant's jobs and checks in one tree (no sidebar); tenants fold, `f` problems works
  across them, `P` and the tenant's pause button only on a tenant row, whose detail is its
  summary. Rows are keyed by tenant / job / check and the selection by key (two tenants may both
  have a job `server`). Spec `docs/private/specs/2026-12-04-kitchen-inspector-tree-design.md`,
  plan `docs/private/plans/2026-12-04-kitchen-inspector-tree.md`. Not yet seen live (no
  ledger migration; reload is the author's call).
- **Worktrees** (2026-12-05): a tenant's code repos in `repos`; a cook makes a worktree with
  `kitchen wt add <repo>` (`R/.claude/worktrees/<task>`, branch `kitchen/<task>`), `spawn
  --worktree` for `root`; both recorded with their owner (ledger v13 `worktrees`); the brief
  carries the rule; `done` and the sous's "Cooks finished" prompt list them; `kitchen wt
  list|gc|rm` (gc removes only owned, merged, clean, unused ones). Found live: 30+ worktrees in
  five places, none ever removed. Spec `docs/private/specs/2026-12-05-kitchen-worktrees-design.md`,
  plan `docs/private/plans/2026-12-05-kitchen-worktrees.md` (deviations and open review
  items: the spec's "Changes after implementation"). Live `kitchen.toml` has `repos` for acme
  and market and the weekly chef job `worktrees` (Mon 10:00); the reload that migrates the live
  ledger to v13 is the author's. Seven acme-shop site repos have no `origin/HEAD` (their
  worktrees stay `unknown` until `git remote set-head origin -a`).
  Since 2026-12-25 `wt rm` / `wt gc` unlink junctions and directory symlinks before `git
  worktree remove` (on Windows git deletes through them), and `wt add` refuses a worktree with
  an earlier cook's work unless `--reuse`. Found live: a raw `git worktree remove` emptied
  `vendor` of a main checkout; a reused task id got an old task's worktree. `spawn --worktree`
  still reuses without the check. Not yet seen live (reload is the author's call).
  Since 2026-12-26 `wt add` and `spawn --worktree` start from a freshly fetched
  `origin/<default>` (`wt::fresh_base`, before `wt.lock`; a failed fetch warns); the first used
  the last fetched one, the second the local HEAD. Found live: a cook's worktree two commits
  behind, without the PR its task built on. Not yet seen live (reload is the author's call).
  Since 2026-12-27 the fetch runs only when a base is needed (a new worktree, or another cook's
  without `--reuse`), asked again under the lock (`wt::locked_with_base`): one a `gc` removed
  meanwhile is made from a fresh base, not from the local HEAD. Not yet seen live.
  Since 2026-12-29 `wt list` / `gc` are about seven times faster (93 worktrees: 128 s → 19 s): a
  plain checkout is recognised without git (`repos::plain_repo`), ignored files are counted with
  `git ls-files --directory` (`git status --ignored` walked the build folders; the count may
  differ by one), and at most four git processes run at once (`repos::par_map`). The checks
  before a removal are as they were, one by one. Not yet seen live (no ledger migration; reload is
  the author's call).
- **A timeout ends the whole process tree** (2026-12-29): a script, `git` or `gh` started by kitchen
  runs in a Windows job object of its own (`src/proctree.rs`; on Unix its process group, as
  before), and a timeout ends the job at once. `taskkill /T` missed a process whose parent had
  exited (Git bash makes them), ended the tree from its leaves, so a script went on to its next
  command, and held the bus for about a second. Found through the flaky test
  `timeout_kills_the_whole_tree`. Not yet seen live (no ledger migration; reload is the author's
  call).
- **The ladder's `sous` step** (2026-12-05, canvas `Inspector` prop `escalation`): `ladder = {
  1 = "sous", 2 = "escalate" }` hands a job's bad checks to the sous without the author, with a
  `fix-<job>` assignment (the source the tenant's autonomy needs); the inspector reads `→ sous`,
  `◐ in work` (a live `fix-<job>` cook), `◌ verify`; a `fix-<job>` cook's `done` runs the check
  at once (ledger v12 `tasks.fix_checked_at`); its brief says `done` only once the fix is live.
  Found live: acme `sentry-sweep` triaged fail (SHOP-4F2), `notify` only, nobody took it. Spec
  `docs/private/specs/2026-12-05-kitchen-sous-reaction-design.md`, plan
  `docs/private/plans/2026-12-05-kitchen-sous-reaction.md`. Not yet run live (reload
  migrates the live ledger to v12: author's call; acme's `checks.toml` needs the new ladder).
- **An acked check needs no look** (2026-12-05, canvas `Inspector` prop `escalation = acked`):
  its verdict stays, dimmed; it leaves `problems`, the tab's count and the folds; the summary
  counts it apart (`✕ 1 acked`, a dim red segment in the bar); the ladder's step reads `acked`
  instead of `◀ now`. Found live: acme `emergency-channel` acked, still counted as a problem.
  Not yet seen live (no ledger migration; reload is the author's call).
- **An ack holds until something new** (2026-12-05, canvas `Inspector` prop `escalation = new
  after ack`): a check script may name what is wrong as `keys`; a key the incident has not
  seen lifts the ack and starts a new incident (a new pass question, no "recovered"; the log
  reads `↻ new after ack: …`). A sous report question has its own key; a check joining an
  open escalation rewrites its text. Ledger v14 (`check_state.keys`,
  `check_results.new_keys`). Spec `docs/private/specs/2026-12-05-kitchen-incident-keys-design.md`,
  plan `docs/private/plans/2026-12-05-kitchen-incident-keys.md`. Found live: acme
  `emergency-channel` acked, a new Slack alert would have reached nobody. acme's
  `slack_alerts.py emergency` sends `keys` (the open alerts' `ts`). Not yet run live (reload
  migrates the live ledger to v14: author's call).
- **A FAIL always has a next step** (2026-12-06, canvas `Inspector` prop `escalation = you →
  sous`): the default ladder is `{1 = "sous", 2 = "escalate", 3 = "page_me"}` (was `notify`
  first); `kitchen jobs hand T/JOB[/CHECK]` and the inspector's `s` / `[→ sous]` hand failing
  checks to the sous at once (`fix-<job>`, as the `sous` step); a check row has `[↻ run job
  r]`; detail buttons wrap. Spec: the inspector design §8. Found live: nova's checkup FAILed,
  `notify` only, no button but ack. Not yet seen live (no ledger migration; reload is the
  author's call; tenants need `install-skills` for the sous skill).
- **The language of the pass** (2026-12-03): `language = "ru" | "en"` in `[defaults]` or a
  tenant. Kitchen's pass texts and options in it (`src/lang.rs`); the cook's brief names it;
  `kitchen status` opens with `language: Russian`, which the sous and chef skills follow. Unset:
  as before. Spec `docs/private/specs/2026-12-03-kitchen-language-design.md`. Not yet seen
  live (no ledger migration; tenants need `install-skills` for the sous skill).
- **Any agent, phase 1** (2026-12-21): what differs between agents sits behind
  `src/agent/` (`AgentKind`: launch line, session, usage, pane commands, dialogs, role
  prompt); Claude Code is the `claude` adapter, anything else `plain`. `agent`, `model`,
  `effort`, `[defaults.cook]`, `[tenant.cook]` in `kitchen.toml` (`Config::resolve`); the
  ledger records each agent's kind (v20). An answer is refused when the pane shows another
  dialog than the one asked. Spec `docs/private/specs/2026-12-21-kitchen-any-agent-design.md`,
  plan `docs/private/plans/2026-12-21-kitchen-any-agent.md`; phase 0 (Codex lab spike):
  `docs/private/acceptance/2026-12-21-codex-spike-lab.md`. Lab suite: 11 of 15 pass; the
  other four (two image pastes, the board paste, the draft in the field) fail the same at the
  base. No behavior change for Claude. Not yet seen live (reload migrates the live ledger to
  v20: author's call). Next: `kitchen ask` and role texts (phase 2), Codex (phase 3).
- **Any agent, phase 2** (2026-12-21, canvas `Pass` prop `ask`, `Thread` prop `plain`; plan
  `docs/private/plans/2026-12-21-kitchen-any-agent-phase2.md`):
  - `kitchen ask` puts an agent's question on the pass; the answer is a queued delivery row
    for the conversation that asked (`bus::deliver_queued`). If it cannot go or may have gone
    (agent closed, moved to another task, bus stopped mid-send), it comes back on the pass:
    resend / hand to the sous / drop.
  - Every text for an agent is rendered for its kind (`agent::render_for`, `ask_with`). A
    non-Claude agent's role comes as a file (`.state/roles/`, a cook's brief); skills go only
    where a Claude role runs.
  - Plain mode on the board: the pane's screen as the thread, compact and restart dimmed, wake
    starts anew.
  - Lab test `lab_ask_round_trip` (a live Claude cook asks, the answer arrives as `Answer to
    #N`).
  - After the Codex review of phase 2 (2026-12-22), ledger v21: an `ask` records the session
    and task it was asked in and the answer goes there; only an open `ask` takes an answer;
    each delivery transition is one savepoint; a Herdr error other than a refusal puts an
    answer back as "maybe delivered" (a message is retried; after a crash a message is queued
    again); a withdrawn row is never sent; an answer back on the pass is the human's again;
    "hand to the sous" gives the sous the question, the answer and why; a closed agent's open
    asks close; a plain cook starts anew from the brief it was given; an agent that cannot
    resume (`AgentKind::resumes`) starts anew with its role; `ask` takes at most 9 options; a
    tenant id may not contain `\`, `:` nor start with `.`. `lab_ask_round_trip` now checks
    the pane; not run since.
  - Not yet seen live (reload migrates the live ledger to v21: author's call; tenants need
    `install-skills`).
- **Any agent, phase 3: Codex** (2026-12-23; plan
  `docs/private/plans/2026-12-22-kitchen-any-agent-phase3.md`): the `codex` adapter
  (`src/agent/codex.rs`, `codex_usage.rs`, `codex_dialog.rs`).
  - Sessions by id under `$CODEX_HOME/sessions` (adopt and resume too); launch with `-m`,
    effort and `--add-dir <home>` (no approval or sandbox mode: the user's).
  - Tokens, context, window, model and the session's name on the board; cost estimated from
    `[prices."<model>"]` in `kitchen.toml`, unknown (`—`, in no budget) without a price;
    `kitchen status` names the unpriced agents.
  - Compact, restart (`/new`, then `1` only when its menu is on the screen), rename; the
    approval menu as a dialog on the pass, "No, …" also with words.
  - Lab test `lab_codex_cook` passed on 2026-12-23
    (`docs/private/acceptance/2026-12-23-codex-cook-lab.md`), with Codex's sandbox and
    approvals off (the author's shell function `codex`). Not yet seen: the sandbox, the live
    approval menu, restart in a git repo. No ledger migration beyond v21.
- **Any agent, phases 4 and 5** (2026-12-23, canvas `Thread` prop `tools = output`; plan
  `docs/private/plans/2026-12-23-kitchen-any-agent-phase4.md`):
  - The Codex thread on the board, from the rollout's `item_completed` items
    (`src/agent/codex_thread.rs`, `AgentKind::thread`); a command's output (last 40 lines)
    unfolds under its line on a click (`Target::ToolOutput`). Claude's thread is unchanged.
  - `SETUP.md` asks which agent kitchen runs (Claude Code, Codex, both); a test loads its
    Codex blocks. Codex needs v0.4.0.
  - Found by that test: `[defaults] agent = "codex"` with no `agent_cmd` launched `claude`.
  - Codex's own question tool (`request_user_input_async`) leaves its question in the pane:
    the role texts forbid it. Not yet checked with a live Codex.
- **Rebuild and restart** (`scripts\reload.ps1`, action "Kitchen: rebuild & restart";
  `kitchen shutdown`, `ensure --after-maintenance --wait`): spec
  `docs/private/specs/2026-11-26-kitchen-reload-design.md`, plan
  `docs/private/plans/2026-11-26-kitchen-reload.md`. Run in `kitchen-lab` on 2026-11-26
  (`docs/private/acceptance/2026-11-26-reload-lab.md`). Not yet: the action invoked, the first reload of
  the live install (author's call).

## Where things live

| Path | What |
|---|---|
| this repo | development. `target\release\kitchen.exe` is what the linked plugin runs. |
| the **live kitchen home** (the `home` in the plugin config below; the author's local notes name it) | runtime, not code: `kitchen.toml`, `portfolio.md`, `cook-lean.json`, `START.md`, `.state\ledger.sqlite`. The chef runs there. |
| `%APPDATA%\herdr\plugins\config\herdr-kitchen\config.toml` | points the plugin at the home. |

## Rules for working here

- **Branches:**
  - by default, work directly in the current checkout on `main`;
  - use a branch or a git worktree (`.claude\worktrees\<branch>` in this repo, ignored by git) only when the author
    asks for one. Merge it back with `--ff-only` or `--no-ff` after a green suite;
  - push a finished batch of changes at once: suite and clippy green → commit → `git push`
    of `main`, without asking. Tags, releases and the live reload still need the author's OK.
- **UI changes start in the design:** update the Claude Design canvas (`docs/design/README.md`
  has the link; publish through the Artifact tool, then copy the files back into
  `docs/design/canvas/`), show the author, then build.
- **TDD:** write a failing test first (`FakeHerdr` + in-memory ledger), watch it fail, then fix.
  Run `cargo test` and `cargo clippy --all-targets`.
- **Live Herdr:** use only the isolated session `kitchen-lab`
  (`herdr --session kitchen-lab server`). Run lab tests serially:
  `HERDR_SESSION=kitchen-lab cargo test --test lab -- --ignored --test-threads=1`.
  - **Never** create, close or prompt anything in the author's live/default Herdr session from
    tests.
  - **Start the lab server only from a lab environment:**
    - `KITCHEN_HOME` set to a throwaway home;
    - the inherited `HERDR_SOCKET_PATH`, `HERDR_PANE_ID`, `HERDR_TAB_ID` and
      `HERDR_WORKSPACE_ID` removed.

    The reason: starting any Herdr server runs the plugin's startup hook (`kitchen ensure`
    with the linked exe). Without that env it opens a lab bus on the live ledger, which
    cancels live cooks' tasks.
  - `herdr plugin link/unlink` affects every session: ask first.
- **Updating Herdr:** since 2026-12-29 the author's machine runs a patched Herdr (`herdr --version`
  ends in `-kitchen<N>`; it cuts the server's CPU use on Windows, upstream issue
  herdrdev/herdr#6577, since `kitchen2` draws on time and answers the API at once, and since
  `kitchen3` has `pane.mark_seen` for the board).
  `herdr update` replaces it with the official build and the fixes are gone.
  Before an update read `docs/private/upstream/herdr-fork.md`: is it fixed upstream, how to
  measure, rebuild, swap and roll back.
- **Rebuilding the installed exe:** `scripts\reload.ps1` (or the action "Kitchen: rebuild &
  restart"). It builds aside, swaps `target\release\kitchen.exe` and restarts the bus and the
  board; the agents keep their panes. Running it against the live session is the author's call:
  the new exe migrates the live ledger. In the lab pass `-InstallDir <scratch>`.
- **Never run a dev or worktree build against the live home** (`KITCHEN_HOME` = the plugin config's `home`),
  not even `status`.
  - Every command opens the live ledger and migrates its schema, after which the installed
    release refuses it. That happened on 2026-11-26 (v3 → v4).
  - Check a live `kitchen.toml` with the release exe or in a throwaway `KITCHEN_HOME`.
- **Language:** code comments and docs in English; talk to the author in Russian.
- **No subagents** unless the author allows them.
- **Codex second opinion / review** (the author asks to run something through Codex): use the
  `/codex-review` skill (`~/.claude/skills/codex-review`).
  - It runs `codex exec` (high, read-only, `-o result.md`, stdin closed) in the background;
    Claude verifies every finding before reporting.
  - **Resume:** `codex exec resume <session-id> - < file` (no `-s` on resume).
  - **Cut-off answer:** if it stops before the final answer, resume and ask for the findings now.
- **Isolation is a feature.** Nothing may carry one tenant's data into another tenant's agent.
