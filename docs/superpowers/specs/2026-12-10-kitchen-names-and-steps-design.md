# Kitchen: agent names, task steps, questions through the dialog (design)

Status: implemented, 2026-12-10 (plan `docs/superpowers/plans/2026-12-10-kitchen-names-and-steps.md`).
Brainstormed and grilled with the author the same day. Not yet run live.

## 1. Why

The board is where the author finds who works on what. Today it fails at both ways he uses it:

- **By number.** He has a tracker number (`ACME-3609`) and wants to see at once whether a cook
  already works on it.
- **By glance.** He scans the brigade and wants to read, from each row, what that cook is doing.

Live names are free-form and mixed (2026-12-10 ledger): `crowdsec` holds task
`fix-emergency-channel` while its tracker number `ACME-3609` sits only in the title; `checkout`
holds `MRK-524`; scheduled cooks are `sentry-sweep-1210-0958`. Tab names follow a rule
(`<name>@<tenant>`), the name inside them does not.

Progress: the brigade already has a subtasks bar, fed by a tenant script reading the tracker. It
shows nothing live: only acme has a script, and it is called with kitchen's task id
(`fix-…`, `jobs-acme-daily`), which the tracker does not know (the one stored list is a 404).
A single task has no progress at all. The author wants a bar of the task's big steps, and wants
the steps to also stop a cook from skipping what is mandatory (deploy check, Sentry, hours,
closing the task).

Questions: an agent that asks in plain text and waits never reaches the pass. The cook skill
already forbids it; the sous and chef skills do not.

## 2. Goals, non-goals, anti-goals

- **Goals:**
  - every cook's name is `<ref> <short>`: the tracker number first (kitchen's task id when there
    is none), then 2–4 words of what it does. Kitchen composes it; tab, brigade row, `--to` and
    the board filter use it;
  - the name follows the cook's current task (a handoff renames it and its tab);
  - step templates per kind of task, in config, defaults and per tenant; kitchen ships none;
  - the sous picks a template at hire, the cook may switch it with a reason; required steps gate
    `kitchen done` (skippable with a reason);
  - one progress bar per row: tracker subtasks when the script returns any, else the steps;
  - the subtasks script gets the tracker number;
  - sous and chef skills: every question goes through `AskUserQuestion`.
- **Non-goals:**
  - a bus fallback that catches plain-text questions (the author: the skill rule is enough for now);
  - renaming the sous, the chef, the inspector, commis;
  - steps for the sous or the chef;
  - kitchen reading trackers (still the tenant script's job; "subtasks assigned to me" is the
    script's filter).
- **Anti-goals:**
  - a gate so strict that cooks pick `none` to dodge it: switching the template is visible on
    the board with its reason;
  - a template baked into kitchen that another user must undo;
  - one tenant's templates or steps reaching another tenant's agent.

## 3. Approaches

Names (the author picked 1):

1. **Kitchen composes the name** from `--ref` (optional tracker number) and `--short`. One
   format for every agent, no parsing, the subtasks script gets `ref` directly. Costs a ledger
   migration; live cooks keep old names until renamed or handed a new task.
2. **The agent writes the name, kitchen checks a pattern.** Less code; the number must be parsed
   back out of a string. Fragile.
3. **Only the board draws `number + title`.** No migration; tabs and `--to` stay free-form,
   which is the mess being removed.

Name on a handoff (the author picked "follow the task"): the name shows the current task; past
tasks are in history. The other option kept the topic name, which breaks lookup by number.

Who picks the template (the author picked c): (a) the sous at hire; (b) the cook after reading
the task; (c) the sous at hire, the cook may switch with a reason shown on the board.

Steps storage (Claude's call, agreed): a new `steps` table, not the `subtasks` table. Other owner
(the cook writes them, not a script) and other fields (required, skipped, why).

## 4. Names

- `kitchen spawn` takes `--ref <NUMBER>` (optional) and `--short <words>` (required for a new
  cook); `--name` goes. Same for `kitchen assign --session` (`--short`, `--ref`), plan items
  (`ref`, `short` instead of `name`) and `spawn --to` (new `--ref`/`--short` for the new task).
- Name = `<ref or task id> <short>`, one space: `ACME-3609 crowdsec-bans`,
  `fix-security-audit composer-advisories`, `MRK-525 aftership-replacement`.
  - `ref`: `[A-Za-z0-9_.-]+`, as the tracker writes it.
  - `short`: lower-case kebab, ≤ 32 chars; kitchen slugs what it gets (`spawn::slug`). The
    skill asks for 2–4 words; kitchen refuses only 0 or more than 4.
- Scheduled cooks: `<job> <kind>` (`sentry-sweep checkup`); kitchen composes it, no `--short`.
- The tab is `<name>@<tenant>`, as today.
- Where a cook name is an argument (`spawn --to`, `herdr` lookups in kitchen, plan approval), the
  full name or the ref alone matches; a ref that matches two live cooks of the tenant is an error
  naming both.
- `kitchen rename --ref X --short Y` (the cook itself, or its tenant's sous with `--cook`):
  renames a live cook and its tab. For a cook that learns its tracker number late (the crowdsec
  case) and for the live cooks that predate this change.
- A handoff (`spawn --to`) renames the cook to the new task's name.
- The board filter matches the name, hence the number.
- The Claude session carries the tab's name too (2026-12-12; found live: the board named a
  cook, its session in Claude's prompt box, `/resume` and the terminal title had none):
  - every launch passes `--name <name>@<tenant>` (`sous@acme`, `chef`), and so do a wake and
    a chef resume (`commands::session_name`, `with_name`);
  - the bus reads the session's name from its transcript (the newest `custom-title` line) and
    types `/rename <name>` into a resting pane (idle or done) whose session is named otherwise:
    after `kitchen rename`, a handoff, or for agents started before `--name`. Not while it works
    or waits on a dialog; once per 5 min until the transcript shows the name. The rename is no
    prompt in the agent's thread. Lab test `lab_rename_a_resting_session`.
- Ledger v15: `tasks.ref`, `tasks.short`. `agents.name` stays the stored name.

## 5. Steps

### 5.1 Templates

```toml
[defaults.step_templates.bugfix]
when  = "a bug in code that ships to prod"
steps = [
  "red test", "fix", "green test",
  { title = "deploy", required = true },
  { title = "check the deploy", required = true },
  { title = "Sentry and alerts", required = true },
  { title = "log hours", required = true },
  { title = "close the task", required = true },
]

[[tenant]]
id = "acme"
[tenant.step_templates.bugfix]     # replaces the default of the same name for acme
...
```

- A template: name, `when` (one line, shown to the sous and the cook), steps; a step is a string
  (optional) or `{ title, required }`.
- A tenant sees the defaults plus its own; its own win by name.
- `none` is built in: no steps, no gate.
- Kitchen ships no templates; the README shows the example above.
- Config load rejects: a template with no steps, a name `none`, an empty title.

### 5.2 Who sets them

- **Hire.** When the tenant has any template, `spawn` (and `--to`, `--resume`) requires
  `--steps <template|none>`; without templates `--steps` is optional. Kitchen copies the
  template's steps into the task's list at hire.
- **The brief** names the template, its `when`, its steps (required marked), and the commands.
- **The cook:**
  - `kitchen steps` — print the list;
  - `kitchen steps add "<title>" [--after N]` — its own steps (never required);
  - `kitchen steps done N` — mark a step done (any order);
  - `kitchen steps skip N --why "..."` — skip a required step;
  - `kitchen steps template <name|none> --why "..."` — switch the template: required steps are
    replaced by the new template's, done marks and the cook's own steps are kept by title,
    event `steps_template_changed` with the reason.
  - The cook skill: write the plan at the start, mark as it goes, big steps only.
- **Without templates** the cook may still `steps add`; nothing is required.
- **Scheduled cooks:** no template. **`fix-<job>` cooks:** `steps = "<template>"` on the job in
  `checks.toml` (optional); the sous hires them, and `spawn` uses the job's template when
  `--steps` is not given.

### 5.2a Split steps (2026-12-16)

Found live: acme ACME-3794 (template `config`) sat at `[~] 1 make the changes`, 0/4, through an
hour of inventory, questions and edits; the cook never added its own steps, so the bar said
nothing. The template's work step is one line however large the work is.

- A template step may be `{ title, split = true }`: the work itself. `kitchen steps start N` and
  `done N` refuse it and name `kitchen steps split N "<step>" "<step>" ...` (at least two
  titles).
- `split` replaces the step with the cook's own steps, in its place, each with `group` = its
  title, required when it was. Numbers stay flat. A step added (`add --after M`) right after
  a grouped step joins its group.
- The brief lists it as `N. fix (split it first)` and asks for 3–8 concrete steps once the cook
  knows what the work takes.
- Board and `kitchen steps`: the group is an unnumbered `▾ fix 1 of 3` line over its steps (`├`
  / `└` guides); a step still to split reads `⇣ split` in amber with the command under it
  (canvas `Subtasks`, `bounty`, `listly`). Progress counts the list as stored, so the group's
  steps, not the template's one line.
- Ledger v19: `steps.split`, `steps.grp`; event `step_split`. A queued handoff carries `split`
  as a third item field.

### 5.3 The gate

- `kitchen done` (status `done`) refuses while a required step is neither done nor skipped, and
  lists them. `done --status failed|canceled` is not gated.
- Skips and a template switch show on the board (the row's bar, the right panel) and in history.

### 5.4 Ledger

Ledger v15 (with §4): `tasks.steps_template`, `tasks.steps_why` (the last switch's reason) and a
table `steps(tenant, task_id, idx, title, required, state open|done|skipped, why, at)`, keyed by
the task row. Events: `steps_set`, `step_done`, `step_skipped`, `steps_template_changed`.

## 6. Progress on the board

- One bar per cook row: the tracker subtasks when the script returned a non-empty list, else the
  steps (done + skipped of total). Same bar and colors as today (`table.rs`, `cards.rs`).
- A skipped required step makes the bar's count read `6/8 ·1 skipped` (exact look: canvas).
- The right panel (`s`) shows the subtasks or, without them, the steps: checkbox, title, required
  mark, skip reason, the template and a switch reason.
- The subtasks script gets `KITCHEN_TASK = ref` when the task has one, else the task id; it keeps
  filtering "assigned to me" itself (README contract).
- **UI first:** canvases `Main` (name, bar from steps), `Subtasks` (steps panel), `Cards` are
  updated and shown to the author before building.
- The brigade table's `TASK` column now repeats the name's number. Claude's call for the canvas:
  drop it and its `task` toggle; the name cell carries the number (state-colored as the TASK
  cell is today).

## 7. Questions through the dialog

- Sous and chef skills get the cook's rule: every question to the human goes through
  `AskUserQuestion`, never plain text and wait. A question without natural options still goes
  there: the dialog's free-text option carries the answer.
- The chef talks with the author in chat; the rule still applies to questions it waits on.
- No bus change.

## 8. Rollout

- Ledger v15 migration: existing tasks get `ref = NULL`, `short = NULL`; live agents keep their
  names. Reload is the author's call.
- After the reload the sous of each tenant renames its live cooks with `kitchen rename`
  (the sous skill says so once); tenants need `install-skills`.
- Live `kitchen.toml`: the author's templates go in `[defaults.step_templates]` (bugfix from §5.1
  as a start); `--steps` becomes required for tenants with templates only.

## 9. Left to the builder

- Exact CLI help text, error wording, event payloads.
- Whether Herdr accepts a space in a tab name (it should: titles carry `·`); if not, the tab uses
  `<ref>-<short>@<tenant>` and the board still shows the space.
- Migrating plan files with `name` (refuse with a clear message: "use ref/short").
