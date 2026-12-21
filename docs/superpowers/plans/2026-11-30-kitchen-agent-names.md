# Agent tab names `<name>@<tenant>` — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** every tenant agent's Herdr tab is `<name>@<tenant>`. New tabs are created that way;
`kitchen ensure` renames the live ones.

**Architecture:**
- **The name:** one helper builds it.
- **New tabs:** the two places that open agent tabs use it: `start_sous`, and `spawn::launch`
  (cooks, resumes, scheduled cooks).
- **Live tabs:** `ensure_with` renames the tabs of live sous and cooks through a new
  `HerdrApi::tab_rename` (Herdr `tab.rename {tab_id, label}`).

**Tech Stack:** Rust; tests with `FakeHerdr` / `Kit`.

**Spec:** `docs/superpowers/specs/2026-11-30-kitchen-agent-names-design.md`.

## Global Constraints

- Work on `main`. `cargo test` and `cargo clippy --all-targets` are green after each task.
- The format is exactly `format!("{name}@{tenant}")`. `chef`, `kitchen`, `bus` and `run` keep
  their labels.
- A rename failure never fails `ensure`: it adds `could not rename <tab>: <error>` to the
  output and goes on.
- Live Herdr only in `kitchen-lab`, with a throwaway home (AGENTS.md).

## Review Focus

- **A tab already named right** is not renamed again (no Herdr call). Test in Task 2.
- **A live agent whose pane is gone** from the snapshot: skipped, no call. Test in Task 2.
- **The chef, and an agent without a tenant:** never renamed. Test in Task 2.
- **A cook whose pane is still `starting:…`:** `pane_agents` already filters it out; covered by
  using `pane_agents`. Test in Task 2.
- **Herdr refusing `tab.rename`** (an old server): `ensure` still starts the bus and the
  board. Test in Task 2.

---

### Task 1: `tab_rename` in the API; new tabs use the rule

**Files:**
- Modify: `src/herdr/mod.rs` (trait `HerdrApi`: `fn tab_rename(&self, tab_id: &str, label: &str) -> anyhow::Result<()>;`)
- Modify: `src/herdr/client.rs` (call `tab.rename` with `{"tab_id", "label"}`)
- Modify: `src/herdr/fake.rs` (log `tab_rename {tab_id} {label}`, `check("tab_rename")`,
  update the `TabInfo` label if present)
- Modify: `src/commands/mod.rs` (`pub fn agent_tab(name: &str, tenant: &str) -> String`)
- Modify: `src/commands/setup.rs:280` (`start_sous_within`: label `agent_tab("sous", &t.id)`)
- Modify: `src/commands/spawn.rs:311` (`launch`: label `agent_tab(name, &tenant.id)`)
- Test: `src/commands/setup.rs`, `src/commands/spawn.rs` tests

**Interfaces:**
- **Produces:**
  - `commands::agent_tab(name, tenant) -> String`;
  - `HerdrApi::tab_rename`.

- [ ] **Step 1: Failing tests.**
  - `start_sous` logs `tab_create w… sous@t`: assert the `FakeHerdr` log contains
    `" sous@t "`.
  - A plain `spawn` with `--name security` logs a `tab_create` whose label is `security@t`.
  - `agent_tab("sous", "acme") == "sous@acme"`.
- [ ] **Step 2:** The tests fail (labels `sous`, `security`).
- [ ] **Step 3:** Implement. Existing tests that assert the old labels change to the new
  ones, as the spec says.
- [ ] **Step 4:** Green; clippy clean.
- [ ] **Step 5:** Commit `feat: agent tabs are named <name>@<tenant>`.

### Task 2: `ensure` renames live agent tabs

**Files:**
- Modify: `src/commands/setup.rs` (`ensure_with`; new `fn rename_agent_tabs(ctx: &Ctx, snap: &Snapshot) -> Vec<String>`)
- Test: `src/commands/setup.rs` tests

**Interfaces:**
- **Consumes:** `agent_tab`, `HerdrApi::tab_rename` (Task 1), `Ledger::pane_agents`.
- **Produces:** `rename_agent_tabs` returns the output lines: `renamed <old> → <new>` and
  `could not rename <tab>: <e>`.

**Rule:**
- For each agent in `pane_agents()` with role Sous or Cook and a tenant: find its pane in the
  snapshot, then its `tab_id`, then the tab's label (if the tab is listed).
- If the label is not `agent_tab(name, tenant)`, call `tab_rename`.
- Run it inside `ensure_with`, after the board, with the same snapshot.

- [ ] **Step 1: Failing tests.**
  - `ensure_renames_live_sous_and_cook_tabs`:
    - a sous on `ps` and a cook `security` on `p1`, both with `TabInfo` labels `sous` and
      `security`;
    - after `ensure`, the log has `tab_rename tab-ps sous@t` and `tab_rename tab-p1 security@t`;
    - the output contains `renamed sous → sous@t`.
  - `ensure_leaves_right_tabs_alone`: the label is already `sous@t` → no `tab_rename` in the log.
  - `ensure_skips_gone_panes_and_the_chef`: a chef agent, and a cook whose pane is not in the
    snapshot → no `tab_rename`.
  - `ensure_survives_a_refused_rename`: `fail("tab_rename")` → `ensure` returns `Ok`, the output
    has `could not rename`, and the bus is started.
- [ ] **Step 2:** The tests fail.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Green; clippy clean.
- [ ] **Step 5:** Commit `feat(ensure): rename live agent tabs to <name>@<tenant>`.

### Task 3: Docs and a lab check

**Files:**
- Modify: `README.md` (the `start-sous` lines: "the `sous@<tenant>` tab"; one line in the
  install/overview section: "agent tabs are `<name>@<tenant>`")
- Modify: `AGENTS.md` (Status bullet)
- Create: `docs/acceptance/2026-11-30-agent-names-lab.md`

- [ ] **Step 1: Lab check** in `kitchen-lab` (throwaway home, `HERDR_*` stripped):
  1. Start the server; the hook starts the release bus.
  2. Start a sous with the release exe (tab `sous`).
  3. Run the dev `shutdown` and `ensure --after-maintenance`.
  4. `herdr tab list` shows `sous@lab`, and the sous pane is unchanged.
- [ ] **Step 2:** Write the acceptance log and the docs.
- [ ] **Step 3:** Commit `docs: agent tab names lab run`.
