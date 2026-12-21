# Inspector tree of all tenants — implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** a tree mode on the inspector tab (`t`): every tenant's jobs and checks in one table,
tenants on top, fold and `all / problems` across tenants, the tenant pause only on a tenant row.

**Architecture:** the view model (`src/tui/inspector.rs`) gains row keys, a tenant head row and a
`tree` builder; `App` (`src/tui/app.rs`) keeps the mode and the selection by key; the drawing
(`src/tui/view/inspector.rs`) drops the sidebar in the tree and draws head rows, the tree header
and the tenant detail. No ledger, bus or schema change.

**Tech Stack:** Rust, ratatui; tests in `src/tui/view/tests.rs` (`mod insp`: `insp_inputs`,
`insp_model`, `insp_app`, `render`, `render_hits`, `lines`, `fg_at`, `key`).

**Spec:** `docs/superpowers/specs/2026-12-04-kitchen-inspector-tree-design.md` (canvas
`Inspector`, prop `mode`).

## Global Constraints

- English in code comments and docs; TDD: a failing test first, then the code.
- Every task ends green: `cargo test` and `cargo clippy --all-targets` (no warnings).
- No ledger, bus, schema or command change. Never touch the live home (`C:\Users\you\kitchen-home`).
- Tenant order: `m.insp_tenants`. The chef home's key is `crate::inspector::sched::CHEF`
  (`"chef"`) everywhere a command, fold or pause names it.
- Verdict order for "worst": `Verdict`'s `Ord` (FAIL > UNKNOWN > WARN > PASS > N/A).
- Copy fixed by the spec (exact): `all tenants`, `⊟ tree`, `no checks`, `no results yet`,
  `file error`, `select a job or check`, `select a tenant row to pause it`,
  `✓ nothing to look at in any tenant · N checks pass · f shows all`, `CHECKS · WORST FIRST`,
  `NEEDS A LOOK`, `JOBS`, and the tenant detail messages in the spec's "Focus on a tenant row".

## Review Focus

- Two tenants with the same job name `server`: is-child, `└─`, fold, selection, `p`, `r`, `a`
  and clicks act on the right tenant (Tasks 1, 3, 4).
- A model refresh that removes rows above the selection: the same key stays selected (Task 3).
- A paused check with a newer FAIL than its stored state: its tenant counts it bad (Task 2).
- A folded tenant with a long name in a narrow table keeps `K bad` (Task 4).
- `f` with a green tenant selected: the header loses that tenant's button (Task 3, 4).

---

### Task 1: Row identity across tenants

**Files:**
- Modify: `src/tui/inspector.rs` (`is_child`, `shown`, new `RowKey`, `key_of`)
- Modify: `src/tui/model.rs:565-571` (`insp_tenants`)
- Test: `src/tui/view/tests.rs` (`mod insp`)

**Interfaces:**
- Produces: `pub enum RowKey { Tenant(String), Job(String, String), Check(String, String, String) }`
  (derive `Debug, Clone, PartialEq, Eq, Hash`); `pub fn key_of(rows: &[InspRow], i: usize) -> RowKey`
  (`Check` only for a check under its job; a one-check job row is `Job`; a head row, Task 2, is
  `Tenant`).

- [ ] **Step 1: Write the failing tests**
  - `is_child_compares_the_tenant`: rows = `rows(m, "acme")` (job `server`, one check `disk`)
    appended after `rows(m, "nova")` with a `server` job of two checks (add `server` with checks
    `a`, `b` to `VNT_JOBS`/results in a local fixture). Assert `!is_child(&all, i)` for acme's
    `server` row and `key_of(&all, i) == RowKey::Job("acme".into(), "server".into())`.
  - `shown_marks_last_per_tenant`: on the same list, `shown(all, |_| Some(true), false)` gives
    nova's `b` `last == true`.
  - `chef_is_listed_with_a_job_file_only`: inputs with `insp.files` holding a `chef` entry with
    an error and no chef jobs; `build_model(..).insp_tenants` ends with `"chef"`.
- [ ] **Step 2:** `cargo test --lib is_child_compares chef_is_listed shown_marks_last` → FAIL.
- [ ] **Step 3: Implement.** `is_child` and `shown`'s `next_child` compare `tenant` and `job`;
  `key_of` as above; `insp_tenants` pushes `CHEF` when a chef job **or** a chef `insp.files`
  entry exists.
- [ ] **Step 4:** `cargo test` and `cargo clippy --all-targets` → green.
- [ ] **Step 5: Commit** `fix(inspector): a row is keyed by tenant, job and check`.

### Task 2: The tenant head row and the tree rows

**Files:**
- Modify: `src/tui/inspector.rs` (new `Head`, field `InspRow::head`, `head`, `tree`)
- Test: `src/tui/view/tests.rs` (`mod insp`)

**Interfaces:**
- Consumes: `RowKey`, `key_of`, tenant-aware `shown` (Task 1).
- Produces:
  - `pub struct Head { pub jobs: usize, pub checks: usize, pub bad: usize, pub counts: [u32; 4], pub worst: Option<Verdict>, pub file: bool, pub error: Option<String>, pub open: bool }`
    (`counts` as `InspState::counts`: pass, warn, fail, unknown).
  - `InspRow.head: Option<Head>`: `Some` on a tenant row only (its `job` empty, `check` None,
    `held` its tenant / all pause, `tenant` its key). Every existing constructor sets `None`.
  - `pub fn head(m: &Model, tenant: &str) -> InspRow` (`open` false; set by `tree`).
  - `pub fn tree(m: &Model, open_tenant: impl Fn(&str) -> Option<bool>, open_job: impl Fn(&str, &str) -> Option<bool>, problems: bool) -> Vec<InspRow>`.
- The rules (from the spec, "What is bad"): leaves = check rows and jobs without checks; `checks`
  = leaves with a verdict other than N/A; `bad` = leaves with `bad(r)` plus 1 for a file error;
  `counts` and `worst` over the leaves; `jobs` = the tenant's `m.insp.jobs`; `file` = it has an
  `m.insp.files` entry. A tenant opens by `open_tenant`, else when `bad > 0`; `tree` skips a
  tenant with `bad == 0` under `problems`, and under an open tenant appends
  `shown(rows(m, t), |j| open_job(t, j), problems)`.

- [ ] **Step 1: Write the failing tests**
  - `head_counts_from_rows_not_state`: a acme check paused (`holds`) whose newest result is FAIL
    while its `CheckState` says PASS → `head(m, "acme").head.unwrap().bad == 1` and `worst ==
    Some(Verdict::Fail)`.
  - `head_with_jobs_but_no_results`: nova has `daily-wrap` and no states → `jobs == 1`,
    `checks == 0`; `tree(m, |t| (t == "nova").then_some(true), |_, _| None, false)` lists nova's
    `daily-wrap` row under its head.
  - `file_error_is_a_problem`: a nova `insp.files` entry with an error → `bad >= 1` and nova is in
    `tree(.., true)`.
  - `problems_drop_green_tenants`: in `insp_model`, `tree(m, |_| None, |_, _| None, true)` has no
    head with `bad == 0`; a green tenant's head is folded in `tree(.., false)`.
- [ ] **Step 2:** run them → FAIL (no `head`, `tree`).
- [ ] **Step 3: Implement** `Head`, `head`, `tree` in `src/tui/inspector.rs`.
- [ ] **Step 4:** `cargo test`, `cargo clippy --all-targets` → green.
- [ ] **Step 5: Commit** `feat(inspector): a tenant head row and the tree of all tenants`.

### Task 3: The mode, keyed selection and keys

**Files:**
- Modify: `src/tui/app.rs` (`App`, `sync`, `insp_rows`, `insp_fold`, `insp_flip_view`,
  `insp_pause_tenant`, `on_inspector`, `mouse`, `Target`)
- Test: `src/tui/view/tests.rs` (`mod insp`)

**Interfaces:**
- Consumes: `RowKey`, `key_of`, `tree`, `InspRow.head` (Tasks 1-2).
- Produces:
  - `App.insp_tree: bool`, `App.insp_open_tenant: HashMap<String, bool>`,
    `App.sel_insp_key: Option<RowKey>`; `sel_insp_row` stays the drawn index.
  - `pub fn insp_pick(&mut self, rows: &[InspRow], i: usize)` sets both index and key.
  - `Target::InspRow(RowKey)`, `Target::InspFold(RowKey)` (were `usize`).
  - `pub fn insp_flip_mode(&mut self, m: &Model)` (`t`).

- [ ] **Step 1: Write the failing tests** (drive with `on_key` / `on_mouse` on `insp_model`):
  - `t_switches_to_the_tree_and_keeps_the_row`: select nova-free acme `server` row, press `t` →
    `insp_tree`, the same key selected, its tenant open.
  - `t_back_from_a_tenant_row_selects_its_first_row`: in the tree on `RowKey::Tenant("acme")`,
    `t` → per-tenant, `sel_insp_tenant == Some("acme")`, `sel_insp_row == 0`.
  - `refresh_keeps_the_selected_key`: select a row, rebuild the model with a row removed above
    it, `sync` → same key, new index.
  - `f_moves_off_a_hidden_tenant_row`: in the tree select a green tenant's head, press `f` →
    the selection is a shown row (first one).
  - `arrows_fold_in_the_tree`: on acme's head `→` opens, `←` folds (`insp_open_tenant`).
  - `P_only_on_a_tenant_row`: on a job row in the tree `P` → `None` and
    `status == "select a tenant row to pause it"`; on a head → `Act::Pause { target: "acme", .. }`.
  - `row_keys_do_nothing_on_a_tenant_row`: `r`, `p`, `a`, `⏎` on a head → `None`,
    `status == "select a job or check"`.
  - `click_targets_carry_the_key`: after `render_hits`, the hit under acme's head is
    `Target::InspRow(RowKey::Tenant("acme".into()))`.
- [ ] **Step 2:** run → FAIL.
- [ ] **Step 3: Implement.** `insp_rows` returns `tree(..)` in the tree (folds from
  `insp_open_tenant` and `insp_open` keyed `(tenant, job)`), else today's rows. `sync`: find
  `sel_insp_key` in the rows; missing → its job's `Job` key, else its `Tenant` key, else row 0;
  then `insp_pick`. Up/Down/fold/`f`/`t`/mouse go through `insp_pick`. Into the tree: open the
  selected row's tenant and job in the fold maps. `←`/`→` in the tree fold/open the selected
  head or job (a check: its job). `P` uses the head's tenant in the tree. Mouse: a key not in the
  current rows does nothing.
- [ ] **Step 4:** `cargo test`, `cargo clippy --all-targets` → green.
- [ ] **Step 5: Commit** `feat(inspector): tree mode (t), selection kept by key`.

### Task 4: Drawing the tree

**Files:**
- Modify: `src/tui/view/inspector.rs` (`draw`, `draw_table`, `summary`, `row_name`, `folded`)
- Test: `src/tui/view/tests.rs` (`mod insp`)

**Interfaces:**
- Consumes: `App.insp_tree`, `InspRow.head`, `Target::InspRow(RowKey)`, `Target::InspFold(RowKey)`.
- Produces: `Target::InspKey('t')` for the `⊟ tree t` button (handled by Task 3's `on_inspector`).

- [ ] **Step 1: Write the failing tests** (render at 160×40 unless said):
  - `tree_has_no_sidebar`: with `insp_tree`, no line contains `TENANT ·`; a line contains
    `all tenants` and `⊟ tree`.
  - `tree_head_rows`: a line has `▸`, `ACM`, `acme`, `· 1 bad` or `checks` as the fixture says;
    the nova line's STATUS is its worst verdict; job rows start two columns right of today's.
  - `tree_button_lit_and_tenant_button_only_on_head`: on a job row no `pause acme`; on acme's head
    `‖ pause acme P` is drawn.
  - `folded_count_survives_a_narrow_table`: at width 100 with a 30-char tenant name, the head's
    line still contains `bad`.
  - `fold_click_at_the_caret`: the `InspFold` hit of a job row in the tree starts two columns
    right of the head's.
  - `tree_summary_counts_all`: the `all N` count equals the sum of every tenant's leaves.
- [ ] **Step 2:** run → FAIL.
- [ ] **Step 3: Implement.** In the tree: no `draw_tenants` / `draw_strip`; the header line
  `all tenants  T tenants · J jobs · C checks` with buttons `⊟ tree t` (lit: `SELECTED_BG`, cream),
  the head's `‖ pause <t> P` on a head row only, `‖ pause all`; the per-tenant header also gets
  `⊟ tree t`. `summary` takes counts from the heads in the tree. Head rows: caret, chip
  (`theme::chip`), name bold `SOUS`, folded text as the spec; STATUS/REACTION per the spec.
  Non-head rows indented by 2 in the tree. A folded suffix is kept and the name cut instead.
  `InspFold` hit at the caret's drawn x. Empty problems in the tree: the spec's line.
- [ ] **Step 4:** `cargo test`, `cargo clippy --all-targets` → green.
- [ ] **Step 5: Commit** `feat(inspector): draw the tree of all tenants`.

### Task 5: The tenant detail, messages, help

**Files:**
- Modify: `src/tui/inspector.rs` (`tenant_detail`, `held_message` / `detail` take `tree: bool`)
- Modify: `src/tui/view/inspector.rs` (`draw_detail`, a worst-first strip)
- Modify: `src/tui/view/help.rs`, the inspector footer line, `AGENTS.md` status
- Test: `src/tui/view/tests.rs` (`mod insp`)

**Interfaces:**
- Consumes: `head`, `Head`, `App.insp_tree`.
- Produces: `pub struct TenantDetail { pub title: String, pub sub: String, pub message: String, pub held: bool, pub strip: Vec<Verdict>, pub needs: Vec<(Verdict, String)>, pub jobs: Vec<String> }`;
  `pub fn tenant_detail(m: &Model, row: &InspRow) -> TenantDetail` (strip sorted worst first).

- [ ] **Step 1: Write the failing tests**
  - `tenant_detail_lists_what_needs_a_look`: on acme's head, the detail has `tenant`,
    `NEEDS A LOOK`, a line `✕ FAIL  disk · job server` and the button `‖ pause acme P`.
  - `tenant_detail_all_green_lists_jobs`: a green tenant's head → `JOBS` and `All N checks pass.
    Kitchen stays silent.`
  - `tenant_detail_under_all_pause`: `holds` all → `All checks paused at HH:MM: resume them with
    ▶ resume all above.`
  - `worst_first_strip_keeps_the_head`: 1 FAIL + 50 PASS at a narrow detail → the first block is
    red and the line ends `+N`.
  - `tenant_held_job_says_tenant_row_in_tree`: nova tenant-paused, a nova job selected in the
    tree → `Resume it on the tenant's row (P)`; the per-tenant view keeps `Resume with the button
    above`.
  - `help_names_t`: the help text contains `t tree / by tenant` and `P on a tenant row`.
- [ ] **Step 2:** run → FAIL.
- [ ] **Step 3: Implement** per the spec's "Focus on a tenant row" and "Focus on a job or
  check"; help and footer lines; one status bullet in `AGENTS.md` (tree mode, not yet seen live,
  no migration).
- [ ] **Step 4:** `cargo test`, `cargo clippy --all-targets` → green.
- [ ] **Step 5: Commit** `feat(inspector): tenant detail in the tree; help names t`.
