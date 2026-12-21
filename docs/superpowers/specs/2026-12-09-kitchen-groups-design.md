# Tenant groups on the board — design (2026-12-09)

## Why

The author runs work and home projects in one kitchen. In the evening the work tenants crowd
the brigade. Groups let the author hide a set of tenants from the brigade with one click.

## Goals

- Any number of groups; a tenant belongs to at most one.
- The brigade tab's top bar has one segment per group, named after the group; a click (or a
  key) turns the group on or off. Several groups can be on at once.
- An off group's tenants (their tenant row, sous, cooks, commis, inspector row; their cards)
  leave the brigade tree and the cards.

## Non-goals

- Nothing else is filtered: the pass, history, the inspector, the header's totals (money,
  tokens, cooks, the pass count) and the budget stay over every tenant.
- No pause: an off group keeps working (checks run, cooks work, questions reach the pass).
  `kitchen jobs pause` stays the way to stop work.
- No groups in the bus, ledger or CLI; no ledger migration.

## Anti-goals

- A question from a hidden tenant must never be missed: the pass shows it as always.

## Approaches

1. **`group` in `kitchen.toml`** (chosen). The board builds the segments from the config and
   keeps which are off in `.state/tui.toml`. Groups change rarely; the config is where
   tenants are set up anyway.
2. Groups kept only by the board (assigned in the TUI, stored in `tui.toml`): needs a whole UI
   to create, rename, delete and assign groups. Rejected: much more code for a rare change.
3. Groups in the ledger: only the board needs them. Rejected.

## Design

- **Config.** The tenant field `group` already exists (`Tenant.group: Option<String>`, a
  display-only tag from the phase-1 spec §2, never read by code). It becomes the board's group.
  The live `kitchen.toml` already has `work` (4 tenants), `clients` (1), `personal` (3), so
  the board shows `work | clients | personal` on first start. No new validation (every
  command loads the config; a value accepted today must not stop the bus): the board trims
  the value, and an empty one means no group.
- **Order.** Groups in order of first appearance among `[[tenant]]` entries. A tenant without
  `group` always shows.
- **Top bar.** On the brigade tab (both views) a segment group after the existing ones: one
  segment per group, labelled with its name as written, lit while on. Short labels (when the
  bar narrows): the first three characters. No groups in the config: no segment group. The
  segments shrink and go with the others (the header's existing layout ladder).
- **Keys.** `1`…`4` already switch tabs, so on the brigade tab `g` then `1`…`9` toggles the
  n-th group, `g` then `0` turns every group on (the way back when the bar is too narrow
  for the segments). Any other key after `g` cancels and is handled as usual; a click or a
  tab change cancels too. Groups past the ninth: mouse, or `g0`. F1 and the brigade footer
  (`g1-9 groups`) list the binding.
- **Persisting.** `Toggles::hidden_groups: Vec<String>` (by name, so reordering the config
  keeps the choice); a name no longer in the config is ignored. Default: all on.
- **Filter.** Applied where the board picks the tree to show (`app::shown_tree`), before the
  text filter: a tenant node of an off group is dropped. The chef row stays; tenants without a
  group stay. All groups off: the chef and the ungrouped tenants.
- **Selection.** If the selected node becomes hidden: in all levels the selection moves to
  the chef row (`NodeKey::Root`); in one level to the first shown row (none when nothing
  shows). A one-level drill into a node of a hidden tenant goes back to the top; a drill
  that the text filter alone hides is kept.
- Opening an agent from the pass (`o`) focuses its Herdr pane and does not select a brigade
  row, so no group needs to turn on for it.

## Left to the builder

- Exact segment group position and spacing (follow the canvas).

## Design canvas

`Main`: the header's `work | home` segments (interactive: a click hides the group's tenants),
prop `groups` (all on / work off / home off), the footer's `g1-9 groups`. The cards view gets
the same segments and the same filter; no separate artboard.
