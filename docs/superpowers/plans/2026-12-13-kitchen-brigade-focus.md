# Brigade focus Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:**
- Drop the card view.
- In the brigade tree, make what needs the author stand out, always on: a red wash and bar,
  dim calm rows, `● N` on parents, `n` / `N`.
- Add a focus mode (`F`).
- Give a folded tenant a summary.
- Turn one-level mode into folders.

**Architecture:**
- **The model** (`src/tui/model.rs`):
  - marks each node `needs` (a question on the pass waits on the author for it) and rolls up
    `needs_below`;
  - computes a tenant's `Summary`.
- **The app** (`src/tui/app.rs`):
  - `visible()` applies focus and the one-level head row;
  - keys and clicks drive it.
- **The table view** (`src/tui/view/table.rs`) draws the highlight, the dimming and the
  summaries.
- No ledger change.

**Tech Stack:** Rust, ratatui (`TestBackend` view tests), crossterm keys.

**Spec:** `docs/superpowers/specs/2026-12-13-kitchen-brigade-focus-design.md`. Canvas `Main`
(`docs/design/canvas/Main.dc.html`, prop `view`) is the picture.

## Global Constraints

- **Needs-you wash:** the theme's `QUESTION_BG` (`#2b2030`, the canvas's `#2c2030` rounded
  to the existing constant). The bar `▌` is in `RED`. The selection (`SELECTED_BG`, a
  `SOUS` bar) wins.
- **Calm rows:**
  - drawn with `Modifier::DIM` on every span except the tenant chip;
  - never the selected row.
- **Summary text, exactly:**
  - the format: `● 1 waiting · 2 working · 1 done · 3 idle · ✕ 1 fail · ▲ 1 warn`;
  - a zero part is left out; `no cooks` stands when the tenant has no cooks;
  - colors: waiting `RED`, working `WORKING`, done `DONE`, idle `IDLE`, fail `RED`, warn
    `AMBER`, separators `DIM`.
- **Keys:**
  - `F` toggles focus; `l` toggles levels (as now); `n` / `N` select the next / previous row
    that needs you;
  - `v` and `c` do nothing any more.
- **Header segments (brigade):**
  - levels: `tree` / `one level` (short `tree` / `one`);
  - focus: `all` / `needs you` (short `all` / `you`);
  - the column segments and the groups follow, as now.
- **The path in one-level mode:** `orcha › acme`, in the table's header line in place of
  `AGENT · TITLE`.
- **Config:** `defaults.card_style` stays a known `kitchen.toml` field, parsed and ignored (the
  live config may set it, and unknown fields are refused). An old `.state/tui.toml` with
  `view` / `style` still loads.
- **Tests:**
  - `cargo test` and `cargo clippy --all-targets` stay green after every task;
  - TDD: watch each new test fail first.
- **Docs and code comments in English.**

## Review Focus

1. **A selected row that needs you:** the cream bar and selection background win, but its
   `● N` parent count and the `n` order still count it. Test: Task 4
   `selected_needs_row_keeps_selection_colors`.
2. **A delegated question (owner `sous`) whose cook's pane is blocked:** not "needs you".
   Test: Task 2 `delegated_question_does_not_need_you`.
3. **`n` with the next needs row under a folded tenant, or in one-level mode under another
   drill:** it unfolds, or drills, and selects. Test: Task 7
   `n_unfolds_and_drills_to_the_row`.
4. **Focus mode with a text filter or a hidden group:** focus applies after both, and the
   tenants it keeps are only those still shown. Test: Task 5
   `focus_applies_after_groups_and_filter`.
5. **One-level mode on the top level:** the head row is the chef, and ⏎ on it focuses the
   chef (no level above), not "up". Test: Task 6 `enter_on_top_head_focuses_the_chef`.

---

### Task 1: Remove the card view

**Files:**
- Delete: `src/tui/view/cards.rs`
- Modify:
  - `src/tui/app.rs` (`View`, `Style`, `Toggles.view/.style`, `Target::View/Style`,
    `grid_cols`, `card_rows`, the card branches of `arrow_lr` / `on_brigade`, keys `v` /
    `c`, tests);
  - `src/tui/view/mod.rs` (draw the table only);
  - `src/tui/view/chrome.rs` (`segments`: levels, columns, groups; no view or style
    segments);
  - `src/tui/view/help.rs` (drop `v` / `c`);
  - `src/tui/runtime.rs` (`load_toggles(state_dir)` without a default style);
  - `src/config.rs` (doc: `card_style` ignored since 2026-12-13);
  - `src/tui/theme.rs` (drop card-only constants and comments if unused after);
  - `src/tui/view/tests.rs` (drop card tests; keep tenant chips on rows, pass and history).

**Interfaces:**
- Produces: `Toggles { levels, tab, thread, insp_tree, insp_problems, cols, hidden_groups }`.
  Task 5 adds `focus`. `load_toggles(state_dir: &Path) -> Toggles`.

- [ ] **Step 1: Write the failing tests.**
  - In `src/tui/runtime.rs` tests, `old_toggles_with_view_and_style_still_load`: `tui.toml` =
    `levels = "One"\nview = "Cards"\nstyle = "A"\n` → `load_toggles(dir).levels ==
    Levels::One`.
  - In `src/tui/app.rs` tests, `v_and_c_do_nothing_on_the_brigade`: pressing `v` then `c`
    leaves `app.toggles` equal to before.
- [ ] **Step 2: Run them.** `cargo test old_toggles_with_view v_and_c_do_nothing`. Expected:
  a compile error (the signature) and a FAIL (`v` changes `view`).
- [ ] **Step 3: Remove the code.** Remove the card view and everything listed under Files.
  Rename the levels segment labels to `tree` / `one level` (short `tree` / `one`).
- [ ] **Step 4: Run the suite.** `cargo test` and `cargo clippy --all-targets`. Expected:
  PASS, no warnings.
- [ ] **Step 5: Commit.** `refactor(board): remove the card view`

### Task 2: Needs-you in the model

**Files:**
- Modify: `src/tui/model.rs` (`Node`, `blank`, `agent_node`, `build_tree`, `roll_up`, tests).
- Modify: any user of `waiting_below` (only the removed cards and model tests after Task 1).

**Interfaces:**
- Produces:
  - `Node.needs: bool`: a question on the pass waits on the author for this row;
  - `Node.needs_below: u32`: nodes below it with `needs`, replacing `waiting_below`.

Rules (spec goal 2):
- **A cook, commis or chef** needs you when a human-owned question asked by it is on the pass
  (`i.human`, kind `Dialog` / `Raw`), or its `disp == Waiting` with no question of it
  delegated to the sous (`i.sous_q`).
- **A sous** needs you for its own `Dialog` / `Raw` / `Plan` / `Proposal` questions in
  `i.human`, or when its pane is blocked (same delegated rule).
- **A `Check` question** (its `agent_id` is the sous) marks `NodeKey::Inspector(tenant)`. It
  no longer makes the sous `Waiting`: `agent_node` skips `Check` as it skips `Plan`.

- [ ] **Step 1: Write the failing tests** in `model.rs` tests.
  - `cook_with_a_question_needs_you`: a human `Dialog` from cook 7 → the cook's `needs`, its
    sous's `needs_below == 1`, the root's `needs_below == 1`.
  - `check_question_marks_the_inspector_not_the_sous`: a human `Check` with `agent_id` =
    sous → the `Inspector(t)` node `needs`; the sous `!needs`, `disp != Waiting`; the sous's
    `needs_below == 1`.
  - `proposal_marks_the_sous`: a `Proposal` → the sous `needs`.
  - `delegated_question_does_not_need_you`: cook 7 `Blocked` in Herdr, its question in
    `sous_q` only → `!needs`.
- [ ] **Step 2: Run them.** `cargo test --lib model::`. Expected: a compile error (`needs`
  unknown).
- [ ] **Step 3: Implement.** Set `needs` in `agent_node` / `build_tree`. Replace
  `waiting_below` with `needs_below` in `roll_up`
  (`needs_below += c.needs_below + u32::from(c.needs)`). Update the old `waiting_below`
  test to `needs_below`.
- [ ] **Step 4: Run the suite.** `cargo test`. Expected: PASS.
- [ ] **Step 5: Commit.** `feat(board): mark what needs you in the brigade model`

### Task 3: A tenant's summary

**Files:**
- Modify: `src/tui/model.rs`.

**Interfaces:**
- Consumes: `Node.needs`.
- Produces:

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Summary {
    pub waiting: u32, pub working: u32, pub done: u32, pub idle: u32, pub cooks: u32,
    pub fail: u32, pub warn: u32,
    /// Done (+ skipped) and total over the cooks with progress; None when none has any.
    pub prog: Option<(usize, usize)>,
    /// The largest context among the tenant's agents (itself, cooks, commis).
    pub ctx_k: Option<i64>,
}
impl Model { pub fn summary(&self, tenant: &Node) -> Summary }
```

How the cooks (the tenant's `Cook` children) count:
- `Waiting` → `waiting`;
- `Working` → `working`;
- `Idle` with `task_status == Some("done")` → `done` (not accepted);
- any other state → `idle`.

`fail` / `warn` come from the tenant's `checks.counts` (`[_, warn, fail, _]`).

- [ ] **Step 1: Write the failing test** `summary_counts_cooks_checks_progress_and_ctx`.
  - Inputs: a tenant with four cooks:
    - one waiting;
    - one working with steps 2 of 5, ctx 300;
    - one done and not accepted;
    - one accepted (Done).
  - Checks: counts `[3, 1, 1, 0]`. The sous has ctx 100.
  - Expect `Summary { waiting: 1, working: 1, done: 1, idle: 1, cooks: 4, fail: 1, warn: 1,
    prog: Some((2, 5)), ctx_k: Some(300) }`.
- [ ] **Step 2: Run it.** `cargo test --lib summary_counts`. Expected: a compile error.
- [ ] **Step 3: Implement `Model::summary`.**
- [ ] **Step 4: Run it.** Expected: PASS.
- [ ] **Step 5: Commit.** `feat(board): a tenant's summary`

### Task 4: Draw needs-you, calm rows and summaries in the table

**Files:**
- Modify:
  - `src/tui/app.rs` (`VisRow` gains `summary: bool` and `head: bool`, both false
    everywhere for now);
  - `src/tui/view/table.rs` (`line`, `prog_spans`, `ctx_spans`, `model_spans`);
  - `src/tui/view/tests.rs`.

**Interfaces:**
- Consumes: `Node.needs`, `Node.needs_below`, `Model::summary`.
- Produces:
  - `VisRow.summary`: draw the tenant's summary in place of its title and roll the columns
    up. Tasks 5 and 6 set it.
  - `pub fn summary_spans(s: &Summary) -> Vec<Span<'static>>` in `table.rs`.

**Drawing rules** (Global Constraints):
- **A row with `needs`:** first cell `▌` in `RED`, every span's bg `QUESTION_BG`. The
  selection overrides both.
- **`● N`:** after the chip or name of a `Chef` / `Kitchen` / `Sous` / `Tenant` row with
  `needs_below > 0`, `RED` bold, before the title.
- **Calm:** `!needs` and either
  - an agent row with disp `Idle` / `Done` / `Asleep`;
  - an inspector row whose `checks_state` is `ok`;
  - a `Sous` / `Tenant` row whose subtree has no `Working` or `Waiting` node.

  A calm row gets `Modifier::DIM` (not on the chip, not when selected).
- **`summary` rows:**
  - the title becomes `summary_spans`;
  - PROGRESS shows `prog`, as a cook's (`▰` bar, `done/total`);
  - CTX shows `ctx_k`;
  - MODEL is blank.

- [ ] **Step 1: Write the failing tests** in `view/tests.rs`, at width 160, all levels.
  - `needs_row_has_red_bar_and_wash`: a cook with a human question, not selected → the bar
    cell is `▌` with fg `RED`, and the bg of its title cell is `QUESTION_BG`.
  - `selected_needs_row_keeps_selection_colors`: the same cook selected → the bar fg is
    `SOUS` and the bg is `SELECTED_BG`; the sous row still reads `● 1`.
  - `parents_show_needs_count`: the chef row and the sous row contain `● 1`.
  - `calm_rows_are_dim`: an idle cook's name cell has `Modifier::DIM`; a working cook's does
    not.
  - `summary_spans_text`: `summary_spans(&Summary { waiting: 1, working: 2, done: 1, idle: 3,
    cooks: 7, fail: 1, warn: 1, .. })` joined ==
    `"1 waiting · 2 working · 1 done · 3 idle · ✕ 1 fail · ▲ 1 warn"`, and
    `summary_spans(&Summary::default())` == `"no cooks"`.
- [ ] **Step 2: Run them.** `cargo test --lib view::tests::`. Expected: FAIL.
- [ ] **Step 3: Implement** in `table.rs`.
- [ ] **Step 4: Run the suite.** `cargo test`, `cargo clippy --all-targets`. Expected: PASS.
- [ ] **Step 5: Commit.** `feat(board): rows that need you stand out, calm rows dim`

### Task 5: Focus mode

**Files:**
- Modify:
  - `src/tui/app.rs` (`Toggles.focus: bool`, `Target::Focus(bool)`, the `F` key, `visible`,
    the folded tenant's summary flag);
  - `src/tui/view/chrome.rs` (the focus segment after levels);
  - `src/tui/view/help.rs`, `src/tui/view/table.rs`, tests.

**Interfaces:**
- Consumes: `Node.needs`, `needs_below`, `VisRow.summary`.

**`visible`, all levels:**
- **The summary flag:** a `Sous` / `Tenant` row has `summary = true` when it is folded
  (`!open`), or when focus is on.
- **Focus on:** keep a node when it is the root, a `Sous` / `Tenant`, `needs`, or
  `needs_below > 0`.
- **A tenant with `needs_below == 0` in focus:** drawn folded. Its `has_children` and caret
  come from its real children.
- **Nothing needs you:** with focus on and no node needing you, the table draws
  `nothing needs you` (dim) under the rows.
- **Order:** focus applies to the tree after groups and the text filter (`shown_tree`).

- [ ] **Step 1: Write the failing tests** in `app.rs` tests.
  - `f_toggles_focus_and_persists_in_toggles`: `F` flips `toggles.focus`; `toml`
    round-trips it.
  - `focus_keeps_needs_rows_ancestors_and_tenants`: tenant `a` has a cook with a question and
    an idle cook; tenant `b` has a working cook. Focus on → rows = root, `a`, the waiting cook,
    `b` (no idle cook, no inspector rows: they do not need you).
    - `b` is not open, has children and has `summary`.
    - `a` has `summary` and is open.
  - `focus_applies_after_groups_and_filter`: with `a`'s group hidden, focus on → no `a` row.
    With filter `zzz`, no rows.
  - In `view/tests.rs`, `focus_with_nothing_waiting_says_so`: the text contains `nothing
    needs you`.
  - In `view/tests.rs`, `folded_tenant_shows_summary`: `collapsed` holds the sous → its line
    contains `1 working`.
- [ ] **Step 2: Run them.** Expected: FAIL.
- [ ] **Step 3: Implement.**
  - Add `Seg`s `all` / `needs you` with `Target::Focus`; a click sets `toggles.focus` and
    syncs the selection like `after_groups`.
  - Help line: `F focus: only what needs you · n / N next / previous that needs you`.
- [ ] **Step 4: Run the suite.** `cargo test`, `cargo clippy --all-targets`. Expected: PASS.
- [ ] **Step 5: Commit.** `feat(board): focus mode, only what needs you`

### Task 6: One level as folders

**Files:**
- Modify: `src/tui/app.rs` (`visible` one-level branch, `on_brigade` Enter, `arrow_lr`,
  `move_brigade` / `sync` if they assume no head), `src/tui/view/table.rs` (caret `▴`, the
  path in the header line), `src/tui/view/chrome.rs` (footer's ⏎ hint), tests.

**Interfaces:**
- Consumes: `VisRow.head`, `VisRow.summary`.

**`visible`, one level:**
- **The head row** comes first: the drilled node (the root when `drill` is empty), depth 0,
  `head = true`, `summary = true` when it is a `Sous` / `Tenant`.
- **Its children** follow at depth 1, each `Sous` / `Tenant` with `summary = true`.
- **Focus** applies to the children as in Task 5 (a tenant always stays).

**The head row's caret and keys:**
- **Caret:** `▴` when `drill` is non-empty, blank on the top level.
- **⏎ or a double click** on the head row runs `go_up` when `drill` is non-empty. On the top
  level it acts as ⏎ on any agent row (focuses the chef).
- **← anywhere** runs `go_up` (as now). **→ on the head row** does nothing.

**The table's header line:** in one-level mode it reads the path (the names from the root to
the drilled node, joined by ` › `) in place of `AGENT · TITLE`.

**The footer's ⏎ hint:**
- `up a level` on a head row with a level above;
- `open` on a one-level child with children;
- else `focus in herdr`.

- [ ] **Step 1: Write the failing tests** in `app.rs` tests.
  - `one_level_top_lists_chef_then_tenants`: `levels = One`, `drill` empty → `rows[0]` is
    the root with `head`, then each tenant at depth 1 with `summary`.
  - `enter_on_head_goes_up_and_selects_where_we_came_from`: `drill = [sous]`, `sel` = the
    head → ⏎ → `drill` empty, `sel_brigade == Some(sous key)`.
  - `enter_on_top_head_focuses_the_chef`: `drill` empty, `sel` = Root → ⏎ returns
    `Some(Act::Focus(chef id))`.
  - `double_click_on_head_goes_up`: two `Target::Row(head)` clicks within `DOUBLE_CLICK` →
    `drill` popped.
  - Update the existing one-level tests (`enter_in_one_level_drills_and_backspace_goes_up`,
    `one_level_right_drills_left_goes_up_in_the_table`) for the head row at index 0.
  - In `view/tests.rs`, `one_level_header_reads_the_path`: drilled into tenant `a` under
    home `orcha` → the header line contains `orcha › a`, and the first row has `▴`.
- [ ] **Step 2: Run them.** Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run the suite.** `cargo test`, `cargo clippy --all-targets`. Expected: PASS.
- [ ] **Step 5: Commit.** `feat(board): one level as folders, its first row goes up`

### Task 7: `n` / `N`: next and previous that needs you

**Files:**
- Modify: `src/tui/app.rs` (a `fn jump_needs(app: &mut App, m: &Model, forward: bool)`, keys
  in `on_brigade`), tests.

**Interfaces:**
- Consumes: `Node.needs`, `shown_tree`, `collapsed`, `drill`.

**Behavior:**
- **The order:** the nodes of `shown_tree` with `needs`, in depth-first (tree) order. Take
  the next after (`n`) or before (`N`) the selection's position in that order, wrapping
  around.
- **All levels:** remove every ancestor of the target from `collapsed`, then select it.
- **One level:** set `drill` to the keys of the target's ancestors below the root, root
  excluded (empty for a tenant, `[sous]` for a cook, `[sous, cook]` for a commis), then
  select it.
- **None needs you:** set `app.status = "nothing needs you"`.

- [ ] **Step 1: Write the failing tests.**
  - `n_cycles_through_needs_rows_in_tree_order`: two cooks with questions in tenants `a`
    and `b` → `n` selects `a`'s, `n` selects `b`'s, `n` wraps to `a`'s; `N` from `a`'s goes
    to `b`'s.
  - `n_unfolds_and_drills_to_the_row`: `a`'s sous in `collapsed` → `n` removes it and
    selects the cook. In `Levels::One` with `drill` empty → `n` sets `drill == [a sous key]`.
  - `n_with_nothing_says_so`: no questions → the status is `nothing needs you`.
- [ ] **Step 2: Run them.** Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run the suite.** `cargo test`, `cargo clippy --all-targets`. Expected: PASS.
- [ ] **Step 5: Commit.** `feat(board): n / N jump to what needs you`

### Task 8: Docs

**Files:**
- Modify: `AGENTS.md` (a Status entry), the spec's "Changes after implementation" if
  anything deviated.

- [ ] **Step 1: Add the status entry.** In `AGENTS.md` Status: "**Brigade focus** (2026-12-13,
  canvas `Main` prop `view`): …" covering:
  - the card view removed;
  - the red wash and bar;
  - dim calm rows;
  - `● N`;
  - the folded tenant summary;
  - focus `F`;
  - one-level folders;
  - `n` / `N`;
  - no ledger migration; not yet seen live (reload is the author's call).
- [ ] **Step 2: Run the suite.** `cargo test`, `cargo clippy --all-targets`. Expected: PASS.
- [ ] **Step 3: Commit.** `docs: brigade focus`
