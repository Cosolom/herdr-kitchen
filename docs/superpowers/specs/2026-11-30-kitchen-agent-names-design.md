# Kitchen: agent tab names — design

Date: 2026-11-30.

## Why

Every tenant has a sous, and its Herdr tab is named `sous`. Cooks' tabs are their bare names
(`security`), and two tenants may both have a `security` cook. Herdr shows these names outside
the tenant's workspace: its agent lists and its own notifications. There the author cannot
tell which sous or which cook it is. Kitchen's own notifications already say the tenant
(`acme › sous-acme`).

## The rule (decided by the author)

The Herdr tab of a tenant's agent is `<name>@<tenant>`, with the tenant id from
`kitchen.toml`:

| Agent | Tab |
|---|---|
| sous | `sous@acme` |
| cook | `security@acme`, `security@nova` |
| adopted thread (cook) | `<cook name>@<tenant>` |
| scheduled cook | `daily-wrap@beacon` (the `⏲` stays in the pane title, as today) |

Kitchen's own tabs stay as they are, one of each: `chef`, `kitchen` (the board), `bus`. The
inspector's run-directory tab `run` stays too.

## Approaches

1. **Name the tab at creation only:** cheap, but the live sous and cooks keep `sous` and
   `security` until they are replaced.
2. **Name at creation, and rename live tabs (picked):** `kitchen ensure` (it runs at Herdr
   start and after a reload) renames the tab of every live sous and cook to the rule, through
   Herdr's `tab.rename`. No agent restarts.
3. **Also rename the ledger names** (`sous-acme` → `sous@acme`): this touches notifications,
   threads, `kitchen status` and `--to <cook>`. Out of scope: those already show the tenant,
   or are typed inside one tenant.

## Design

- **One function** builds the name: `agent_tab(name, tenant) -> String`. It is used by
  `start-sous`, `spawn` (cook, resume, scheduled cook) and `ensure`.
- **`ensure`:**
  - for each live agent with a tenant and a pane, finds the pane's tab (snapshot) and renames
    it when its label differs from the rule;
  - a failed rename is logged and skipped, never fatal (an old Herdr without `tab.rename`
    keeps the old names);
  - a tab the author renamed by hand is renamed back. Kitchen owns the tabs it opened.
- **`HerdrApi`** gains `tab_rename(tab_id, label)`, and `FakeHerdr` records it.
- **Unchanged:**
  - the workspace labels;
  - the ledger names, the board, kitchen's notifications;
  - the cook name rules (`--name`: one lowercase word).

## Left to the builder

- **The pane's tab:** the snapshot already maps it. `PaneInfo.tab_id` names the tab, and
  `TabInfo.label` is its current name.
- **No canvas change:** the names live in Herdr's chrome, not in kitchen's board.
