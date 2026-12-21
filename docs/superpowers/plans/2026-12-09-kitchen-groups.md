# Tenant Groups Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The brigade tab's top bar gets one segment per tenant `group`; turning a group off
hides its tenants from the brigade tree and cards only.

**Architecture:** The existing (unused) `Tenant.group` field becomes the board's group. The
board model carries the groups in config order; `app::shown_tree` drops tenant nodes of off
groups before the text filter; `Toggles::hidden_groups` persists the choice in `tui.toml`;
the header draws the segments; `g` then `1`…`9` toggles by number, `g0` turns all on.

**Tech Stack:** Rust, ratatui, serde/toml.

**Spec:** `docs/superpowers/specs/2026-12-09-kitchen-groups-design.md`

## Global Constraints

- Only the brigade (tree and cards) is filtered; pass, history, inspector, totals are not.
- No bus, ledger or CLI change; no ledger migration; no new config validation.
- `group` is trimmed by the board; empty = no group.
- Group order: first appearance among `[[tenant]]` entries.
- Short segment label: the first three characters (chars, not bytes: `дом` is Cyrillic).
- Keys: `g` then `1`…`9` / `0` on the brigade tab; `1`…`4` keep switching tabs.
- TDD: failing test first; `cargo test` and `cargo clippy --all-targets` clean.
- Never run a dev build against `KITCHEN_HOME=C:\Users\you\kitchen-home`.

## Review Focus

- The selected agent's group goes off: chef in all levels, first shown row in one level (Task 2).
- One-level drill plus a text filter, an unrelated group toggled: drill kept (Task 2).
- `tui.toml` without `hidden_groups` loads; a saved name survives a config reorder (Task 2).
- `g` then a click on the pass then `1`: the digit answers the question (Task 2).
- A Cyrillic group name in the narrow header: cut at three chars, no panic (Task 3).

---

### Task 1: Groups in the board model

**Files:**
- Modify: `src/config.rs` (doc comment of `Tenant.group` only)
- Modify: `src/tui/model.rs` (`TenantView`, `Group`, `Model`, `build_model`, `Model::empty` if it lists fields, tests)
- Modify: `src/tui/runtime.rs:240-253` (fill `group`)
- Modify: every `TenantView { .. }` literal the compiler names (tests in `app.rs`, `view/tests.rs`, `model.rs`, ...): add `group: None`

**Interfaces:**
- Produces: `TenantView.group: Option<String>` (trimmed, `None` when empty);
  `#[derive(Debug, Clone, PartialEq)] pub struct Group { pub name: String, pub tenants: Vec<String> }`;
  `Model.groups: Vec<Group>` in first-appearance order;
  `pub fn groups(tenants: &[TenantView]) -> Vec<Group>`;
  `impl Model { pub fn group_of(&self, tenant: &str) -> Option<&str> }`.

- [ ] **Step 1: Write the failing test** `groups_follow_first_appearance`: tenants
  `a(work) b(home) c(None) d(work)` → `groups == [Group{work,[a,d]}, Group{home,[b]}]`;
  `group_of("c") == None`, `group_of("d") == Some("work")`.
- [ ] **Step 2: Run** `cargo test --lib tui::model`: FAIL (does not compile).
- [ ] **Step 3: Implement.** `runtime.rs`: `group: t.group.as_deref().map(str::trim).filter(|g| !g.is_empty()).map(String::from)`. Doc comment on `Tenant.group`: "The board's group: the brigade's top bar can hide a group's tenants (spec 2026-12-09-kitchen-groups)."
- [ ] **Step 4: Run** `cargo test --lib`: PASS.
- [ ] **Step 5: Commit** `feat(tui): the board model knows tenant groups`.

### Task 2: Hiding groups in the brigade

**Files:**
- Modify: `src/tui/app.rs` (`Toggles`, `Target`, `App`, `shown_tree`, `on_key`, `on_mouse`, tests)
- Modify: `src/tui/runtime.rs` (`save_changed` `*saved = *t` → `saved.clone_from(t)`; `App::new(toggles.clone())`; the test `let mut t = saved.clone()`)

**Interfaces:**
- Consumes: `Model.groups`, `Model::group_of` (Task 1).
- Produces: `Toggles.hidden_groups: Vec<String>` (`Toggles` loses `Copy`, keeps `Clone`);
  `Target::Group(String)`; `App.pending_g: bool`;
  `impl App { pub fn toggle_group(&mut self, m: &Model, name: &str); pub fn show_all_groups(&mut self, m: &Model) }`.

- [ ] **Step 1: Write the failing tests.** Fixture: the existing `app::tests::model` with
  tenant `a` in group `x`, `b` without; build it with a chef whose `tenant` is `None` (the
  `agent()` helper sets `Some("a")` on every agent). Check only the root's children for
  hidden tenants.
  - `an_off_group_leaves_the_brigade`: `toggle_group(&m, "x")` → no node under the root has
    `tenant == Some("a")`, agents 5/7/8/9 absent from `visible()`; `b` and the root remain;
    toggling again brings them back.
  - `hiding_the_selected_agent_selects_the_chef`: all levels, select `Agent(7)`, toggle →
    `sel_brigade == Some(Root)`, still so after `sync(&m)`.
  - `one_level_hiding_selects_the_first_shown_row`: `levels = One`, drill into `a`'s node,
    select `Agent(7)`, toggle → `drill` empty, `sel_brigade` is the first `visible()` row
    (`b`'s node), still so after `sync`.
  - `a_text_filter_keeps_the_drill`: one level, drilled into `a`, filter `b`, add tenant `c`
    in group `y`, `toggle_group("y")` → `drill` unchanged.
  - `g_then_a_digit_toggles_a_group` (via `on_key`): brigade tab, `g`, `1` → `hidden_groups == ["x"]`, tab still Brigade; `g`, `0` → `hidden_groups` empty; `g`, `9` → nothing; `g`, `e` → `pending_g == false` and `e` folds as usual; `2` alone → `Tab::Pass`.
  - `a_click_cancels_g`: `g`, then `on_mouse` on `Target::Tab(Tab::Pass)`, then `1` with a
    dialog question selected → `Act::Answer { reply: Option(1), .. }`.
  - `a_group_segment_click_toggles`: `on_mouse` on `Target::Group("x")` → hidden; again → shown.
  - `an_unknown_hidden_group_is_ignored`: `hidden_groups = ["gone"]` → `visible()` equals the all-on rows.
  - In `runtime.rs` tests, `hidden_groups_survive_save_and_reorder`: `toml::from_str::<Toggles>("levels = \"All\"\n")` gives empty `hidden_groups`; set `["x"]`, `save_changed`, `load_toggles` → `["x"]`.
- [ ] **Step 2: Run** `cargo test --lib tui`: FAIL.
- [ ] **Step 3: Implement.**
  - `shown_tree`: drop root children whose `tenant` has `m.group_of(..)` in `hidden_groups`, then `filter_tree`.
  - `toggle_group` / `show_all_groups`: change `hidden_groups`; clear `drill` if any drill key
    lies under a hidden tenant (look it up in `m.tree`, not in the filtered tree); if
    `sel_brigade` is not in `visible()`, select `Root` (all levels) or `visible().first()`
    (one level); `reset_thread_view()` when the selection changed.
  - Keys, in `on_key` after the input / help checks and before the global keys: if
    `pending_g`, clear it, and on the brigade tab `1`…`9` → `toggle_group(m.groups[n-1])`
    when present, `0` → `show_all_groups`, both return; any other key falls through. `g` on
    the brigade tab sets `pending_g`.
  - `on_mouse`: clear `pending_g` on any click; `Target::Group(name)` → `toggle_group`.
  - Saving: `save_changed` already writes changed toggles.
- [ ] **Step 4: Run** `cargo test --lib`: PASS.
- [ ] **Step 5: Commit** `feat(tui): hide a tenant group from the brigade`.

### Task 3: Segments in the header, cards, help, docs

**Files:**
- Modify: `src/tui/view/chrome.rs` (`Seg`, `segments`, `footer`), `src/tui/view/help.rs`, `src/tui/view/tests.rs`
- Modify: `README.md` (config: `group`), `AGENTS.md` (Status), `docs/superpowers/specs/2026-11-20-kitchen-design.md:156` (group is now the board's group, link the spec)

**Interfaces:**
- Consumes: `Model.groups`, `Toggles.hidden_groups`, `Target::Group` (Tasks 1-2).

- [ ] **Step 1: Write the failing tests** in `view/tests.rs` (model: `acme` group `work`, `nova` group `home`):
  - `group_segments_on_the_brigade_tab`: at width 240 row 1 contains `│ work │ home │` in both
    views; `hit_at(.., "work │")` is `Target::Group("work")`; with `work` hidden its segment
    is `(TEXT, BAR_BG)`, `home` `(SOUS, BORDER)`; the pass and inspector tabs show none.
  - `no_groups_no_segment`: the existing header tests stay green.
  - `short_group_labels_cut_at_three_chars`: a group `дом-работа`, a width that forces short
    labels → `│ дом │`, no panic.
  - `hidden_cards_are_gone`: cards view, `work` hidden → no `Target::Row` of a acme agent in
    the hits; ↓/→ from the chef reaches `nova`'s card.
  - `a_hidden_tenants_question_stays_on_the_pass`: `work` hidden → the acme question's text
    shows in the pass beside the table and on the pass tab; `o` on it → `Act::Open(qid)`.
  - `footer_names_the_group_keys`: brigade footer at width 240 contains `g1-9 groups` when the model has groups, not without.
- [ ] **Step 2: Run** `cargo test --lib tui::view`: FAIL.
- [ ] **Step 3: Implement.** `Seg.full` / `short`: `String`; take `&s.full` / `&s.short` where
  labels are picked. `segments` (both brigade views): when `m.groups` is non-empty push a
  group of `Seg { full: name, short: first 3 chars, target: Target::Group(name), on: !hidden }`
  last. Footer (brigade, when groups exist): `("g1-9", "groups")` before `("/", "filter")`.
  Help, brigade: `g 1-9 show / hide a tenant group (the top bar's segments, config order) · g 0 all on`.
- [ ] **Step 4: Run** `cargo test` and `cargo clippy --all-targets`: PASS, no warnings.
- [ ] **Step 5: Docs.** README: `group = "work"` under the tenant keys with one line. AGENTS.md
  Status: "**Tenant groups** (2026-12-09, canvas `Main` prop `groups`): … Not yet seen live
  (no ledger migration; reload is the author's call; the live `kitchen.toml` already has `work`,
  `clients`, `personal`)."
- [ ] **Step 6: Commit** `feat(tui): group segments in the brigade's top bar` (docs, canvas copy and spec included).
