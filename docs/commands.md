# Commands

## A day in the kitchen

```sh
kitchen install-skills --tenant example-tenant   # once: copies kitchen-sous/cook/chef skills
kitchen install-skills                           # the same for the chef and every tenant (after an upgrade; a running sous or chef is told to read its changed skill)
kitchen ensure                                   # orcha workspace + bus (runs at Herdr startup)
kitchen start-chef                               # chef tab in orcha: "start the sous for X, take Y"
kitchen start-sous --tenant example-tenant       # tab sous@example-tenant in the tenant workspace
kitchen assign --tenant example-tenant --task EX-42
#   → the sous fetches EX-42, writes a brief, runs `kitchen spawn ...`; a cook tab appears
kitchen status                                   # brigade + the pass
kitchen answer 7 --option 2                      # or: --text "use the staging DB"
kitchen open 7                                   # jump to the asking pane in Herdr
```

A cook finishes with `kitchen done`. If its context grew past the retro threshold, `done` refuses
until the cook records a retro (`kitchen retro --file`).

## Commands

| Command | Who | What |
|---|---|---|
| `kitchen bus` | Herdr (bus tab) | Event loop: files questions, notifies, labels, cost and token sampling. One per session. |
| `kitchen ensure [--after-maintenance] [--wait SECS]` | startup hook / reload | Creates `orcha`, the bus tab and the board tab if missing. Refused while a reload runs, unless `--after-maintenance` (which also lifts the marker); `--wait` returns only once the bus beats. |
| `kitchen shutdown [--maintenance]` | you / chef / reload | Closes the bus and board panes kitchen recorded (never a split neighbour, never an agent) and waits for the bus to exit. `--maintenance` leaves a marker (15 min) that keeps `ensure` and `open-board` from restarting the old exe. |
| `kitchen tui` / `kitchen open-board` | board tab / action | The board; focus it (opening it if needed). |
| `kitchen start-chef` | you / action | The chef, like a Herdr agent: running → left alone; asleep → its session resumed in its pane; pane gone → a new tab continues the last chef session; never started → a fresh chef. On the board, writing on the top row does the same with your message. |
| `kitchen start-sous [--tenant T]` | you / chef / action | Opens the sous tab (`sous@T`); without `--tenant`, uses the current workspace. Every tenant agent's tab is `<name>@<tenant>` (cooks: `ACME-3609 crowdsec-bans@T`); `kitchen ensure` renames older tabs of live agents. |
| `kitchen install-skills [--tenant T]` | you | Copies the generic skills and installs kitchen's Claude Code hooks (without `--tenant`: into the chef's home and every tenant, one line each); never overwrites files it does not manage. |
| `kitchen assign --tenant T --task ID [--note "..."]` | you / chef | Unlocks a task for a `command`-mode sous and tells it; `--note` describes a task that has no tracker id. Refused from a sous or cook pane. |
| `kitchen decline --task ID --why "..."` | sous | Turns down an assignment (not this tenant's work, nothing to do): it is removed. A check's `fix-<job>` reaches you on the pass as the sous's report on the job's handed check (ack / run now); any other task reaches the chef. |
| `kitchen propose --task ID [--title "..."] --why "..." [--ask]` | sous | For a task you gave the sous in chat that is more than a few minutes of work: a question on the pass, "hire a cook" (kitchen assigns it as you), "do it yourself", "not needed", or your own words. With `hire` in [`allow`](configuration.md#standing-permissions) it is assigned at once, unless `--ask`. |
| `kitchen assign [--tenant T] --task ID --session S --short "…" [--ref NUM] [--note "..."]` | you / chef | Hands over an existing Claude or Codex session as cook `<NUM or ID> <short>`: the tenant comes from the session's directory (its root or a git worktree of it), and a session still open in a Herdr pane is refused. The sous hires it with `spawn --resume`. Close the old thread first. |
| `kitchen autonomy --tenant T command\|plan\|auto` | you | Switches autonomy at runtime (logged; overrides `kitchen.toml`). |
| `kitchen plan submit --file F` | sous | Files a staffing plan on the pass (`plan` mode). |
| `kitchen plan approve QID [--items 1,3]` / `reject` / `return --comment` / `deliver` | you | Decides a plan; `deliver` re-sends a decision that did not reach the sous. |
| `kitchen delegate QID` | you | Let the sous decide a dialog question. |
| `kitchen snooze QID [--minutes 30]` | you | Hides a question; it notifies again afterwards. |
| `kitchen message sous --text T` | cook | Writes to the cook's own sous (a red test that is not its task, what is left of a task when its context runs full). |
| `kitchen message AGENT --text T` / `nudge-retro AGENT` / `stop AGENT` | you | Prompt an agent (an asleep one is resumed first); ask a cook for its retro; stop a cook (closes its tab, cancels its task). |
| `kitchen wake AGENT` | you | Resume an asleep agent (its pane is there, Claude is not) with its own session. |
| `kitchen install-hooks --tenant T` | you | Installs kitchen's Claude Code hooks into the tenant repo: commis rows, and the return of a turn that ends with a plain-text question (`install-skills` does it too). |
| `kitchen spawn --tenant T --task ID --title "…" --short "…" [--ref NUM] --steps TPL\|none --prompt-file F …` | sous | Hires a cook named `<NUM or ID> <short>` (see [cooks](cooks.md#cook-names-and-steps)): gates, brief, tab, launch. `--steps` is required when the tenant has templates (a `fix-<job>` takes the job's `steps`). `--profile P` starts it with a [cook profile](configuration.md#cook-profiles) instead of `full`. Exit 4 when a gate refuses. |
| `kitchen spawn --tenant T --task ID --title "…" --to C --short "…" [--ref NUM] [--steps TPL] --prompt-file F` | sous | Hands the task to live cook `C` (its full name or its number) of the tenant instead of hiring; the cook takes the new task's name and its tab is renamed: same gates (a done cook needs a free slot, a busy one keeps its own). A done cook gets `Read <brief> …` at once; a busy one gets it from the bus right after its `kitchen done`, once its pane is idle. Refused for a scheduled cook, a cook at the retro context threshold, or one with a task already queued. The brief opens with "You are the same cook, now named …". |
| `kitchen rename [--ref NUM] --short "…" [--cook C]` | cook / sous / you / chef | A cook renames itself `<NUM or task> <short>` (its tab too). With `--cook` (a name or a number) the sous renames one of its cooks, you or the chef any cook. Without `--ref` the task keeps its number. |
| `kitchen steps [show\|add T [--after N]\|start N\|done N\|skip N --why "…"\|template TPL --why "…"\|split N "a" "b" …]` | cook | The task's steps: the list, the cook's own step, marks, a required step skipped, another template (`none`: no steps), a split step broken into the cook's own. |
| `kitchen spawn --tenant T --task ID --title "…" --resume [--prompt-file F]` | sous | Hires the thread handed over with `assign --session`: a new tab in the session's directory runs `claude --resume S 'Read <brief> …'` (a Codex session: `codex resume S`): the thread keeps its history and its next turn is the cook preamble (and `F`). Any autonomy mode; tokens count from the adoption. |
| `kitchen answer QID --option N \| --text T` | you / sous | Answers a question. Exit 2 if the agent did not resume. A multi-select question (`☑` on the pass) takes `--option N --option M` and a `--text` with them: kitchen checks them in the dialog, then presses Submit. After the last question of a multi-question dialog kitchen presses its "Submit answers" step too; with a question left unanswered there, that step goes on the pass. |
| `kitchen ask "QUESTION" [--option A --option B …] [--multi] [--why "…"]` / `kitchen ask --withdraw QID` | chef / sous / cook | Puts a question on the pass from the agent's pane and returns at once; the agent ends its turn. At most 9 options. Your answer reaches the same conversation as a message `Answer to #N (…): …` once its pane rests (other messages may come first). The way to ask for an agent without a dialog of its own (Codex, any other); Claude agents ask through their own dialog. An answer that cannot go (the agent closed or moved to another task) or may have gone (the send was cut off: the bus stopped, Herdr timed out) comes back on the pass with the answer kept: resend it, hand it to the sous, or drop it. |
| `kitchen notice --task ID --title "…" --body-file F [--option A …] [--link URL …]` | sous / cook | Puts information in front of you; nobody waits on it and it is not counted as a question. At most 9 options, `http(s)` links only. The sender hears of it once: `The human read notice #N (…)`, or what you chose or wrote. If the sender has closed since, its tenant's sous hears instead. |
| `kitchen notice list [--unread]` | anyone | Notices with their state and time, newest first (an agent sees its own tenant's). |
| `kitchen notice read N` / `kitchen notice answer N --option K \| --text T` | you | Confirms a notice, or answers it (an option, a text, or both). |
| `kitchen order add --title "…" --said-file F [--task ID] [--part "…" …]` | sous | Writes down what you asked it for in chat (the board's `orders` tab): one request, one order. |
| `kitchen order set N [--state new\|working\|waiting\|asks] [--on "…"] [--now "…"] [--task ID]` | sous | Says where an order stands; `--on` names whom it waits on, or what you must do. |
| `kitchen order plan N "…" …` / `kitchen order part N n [--task ID] [--done] [--title "…"]` | sous | Plans a big order in parts. A part with a task is done once that task is accepted. |
| `kitchen order ready N --body-file F` | sous | The answer: on the order and, as a notice, on the pass. Reading that notice closes the order; an answer to it sends the order back to work. |
| `kitchen order tasked N --task ID` | sous | The tracker task you asked for exists: the order leaves the board. |
| `kitchen order list [--all]` | anyone | Open orders in full, `--all` the closed ones too (an agent sees its own tenant's). |
| `kitchen order close N` / `to-task N` / `reopen N` | you | Closes an order; sends it to the tracker and off the board (at once if it has a task, else once the sous has found or made one); takes either back. |
| `kitchen open QID` | you | Focuses the asking pane. |
| `kitchen done [--status done\|failed\|canceled]` | cook | Finishes the task. Exit 5 while a required step is open (`done` only), exit 3 when a retro is required. |
| `kitchen accept --task ID [--keep "why"] [--tenant T]` | sous / you / chef | Accepts a cook's finished task (`✓` on the board). Kitchen closes the cook `close_accepted` (4h) later, unless it works again, a question, a notice, a message, a draft or a task waits on it, or you have its pane open. `--keep` leaves it open; accepting again without it lets it go. A scheduled cook closes the same time after its run ended, with no acceptance; so does a cook at rest whose task another cook took over. |
| `kitchen retro --file F \| --template` | cook | Records or prints a retro (the cook follows the tenant's retro skill, else `kitchen-retro`). |
| `kitchen status` | anyone | Brigade per tenant, the pass, the unread notices and the open orders. |
| `kitchen profiles` | you / chef | How cooks of a profile on trial compare with the control group so far (see [cook profiles](configuration.md#cook-profiles)). |
| `kitchen wt add REPO [--suffix S] [--base B] [--reuse]` | cook | A worktree of one of the tenant's repos for its task, recorded as its own; prints the path. It starts from `origin/<default branch>`, fetched first (a failed fetch: a warning, and the one known here), or from `--base` as it is (its branch is recorded: `wt list` and `gc` compare with it); a repo with no `origin` starts from its local main branch. Refuses one that holds an earlier cook's work unless `--reuse`. |
| `kitchen wt list [--tenant T] [--fetch]` | sous / you / chef | Every worktree of the tenants' repos: state (`merged`, `unmerged`, `dirty`, `in-use`, `busy`, `unknown`, `missing`), owner, `misplaced`, age, leftovers. A sous sees its own tenant. |
| `kitchen wt gc [--tenant T] [--apply]` | sous / you / chef | Fetch and classify; `--apply` removes owned merged worktrees and empty leftovers (see [worktrees](configuration.md#worktrees)). |
| `kitchen wt rm PATH [--branch]` | you / chef | Remove one worktree (refused when dirty, busy or in use); `--branch` also drops its branch when its HEAD is on a remote ref. |
| `kitchen jobs list [--tenant T]` | anyone | Scheduled jobs: last verdict, next run, failing checks, job-file errors. A tenant agent sees its own tenant. |
| `kitchen jobs run T/JOB` | you / chef | Run on the bus's next tick (within 10 s), or after the run at work. Refused while the job, its tenant or all checks are paused. |
| `kitchen jobs verify JOB` (sous) / `T/JOB` (you / chef) | sous / you / chef | A verification run of the job on the bus's next tick (a sous: only its own tenant's jobs). Its result reaches the pass as for a fix cook; never a schedule change, a pause or an ack. |
| `kitchen jobs pause` / `resume` `--all` \| `T` \| `T/JOB` \| `T/JOB/CHECK` | you / chef | Pause or resume, each level its own switch. All, a tenant or a job: nothing runs (cooks at work finish, open escalations stay). A check: its job still runs it, and its result is recorded but climbs nothing; on resume its streak goes on. |
| `kitchen jobs ack T/JOB/CHECK` (or `T/CHECK`) | you / chef | Stop paging a failing check; it is still watched and recovers as usual. |
| `kitchen jobs hand T/JOB` (or `T/JOB/CHECK`) | you / chef | Hand the job's failing checks (or one) to the tenant's sous now, as the ladder's `sous` step: the `fix-JOB` assignment and a prompt; its fix cook's `done` runs the check. Refused when nothing there fails, it is acked or already with the sous, or the tenant has no sous. |
| `kitchen jobs triage JOB/CHECK ok\|fail --why "..."` (sous, the job's cook) / `T/JOB/CHECK` (you / chef) | sous / cook / you / chef | Decide a WARN: `ok` (this run counts as PASS) or `fail` (the ladder starts). The bus applies it on its next tick. |
| `kitchen jobs report JOB/CHECK --note "..." [--fix "..."]` | sous | Bring the finding on an escalated check back: shown in the inspector; while the check is bad, a pass question with ack / assign `fix-JOB` options that kitchen carries out. |
| `kitchen jobs validate --tenant T` | anyone | Parse the tenant's job file (`chef`: the jobs in `kitchen.toml`) and print each job's next five runs. |
