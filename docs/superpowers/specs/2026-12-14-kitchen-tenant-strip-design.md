# Kitchen — tenants in a strip, board settings, cards back (2026-12-14)

Canvas: `Tenants`, `TenantsFull`, `Settings`, `Cards*` (docs/design/README.md).

## Why

With eight tenants the tree is long; the author wants every tenant's state at a glance in
one line, and the tree of only the tenant they are looking at. The card view comes back
for a trial (removed on 2026-12-13, the author wants to test it more).

## What

1. **A third level mode `tenants`** beside `tree` and `one level` (`l` cycles tree → one
   level → tenants; the top bar's levels segments gain `tenants`). Table view only; the
   cards draw it as `tree`.
2. **The strip**: one line over the table (it wraps when it does not fit): the chef
   (`● orcha`), then every shown tenant (hidden groups leave it) in the tenant order, a `│`
   between every two items. Each item: a dot, then the tenant's chip.
   - Short style: the chip's three letters (`MRK`). Full: the tenant's title on the chip
     (`Marketplace`): `title` in the tenant's `kitchen.toml` entry, default its id.
   - The chef's item: the dot and the home's name in violet, padded like a chip.
   - The picked item (since 2026-12-15, canvas `Tenants` prop `mark = filled + bar`; before,
     the selection background, which hardly showed): the only filled chip (the chef's name on
     violet), and a line of `▀` in its chip color under its dot and chip, one row under the
     strip's line it is on. The others: their chip color's text, no fill, dimmed. An item a
     question waits on (`needs` in it or below): the faint red wash (`QUESTION_BG`).
3. **The dot** rolls up the item's agents (a tenant: its sous, cooks and commis, its
   inspector row's question; the chef: itself, its commis, the chef's jobs row):
   - red `●`: something needs the author (`needs`), or an agent waits (`Disp::Waiting`);
   - else amber `●`: an agent works;
   - else blue `●`: an agent's pane is Herdr `done` (a finish nobody has read);
   - else green `○`: a cook rests without acceptance (`Disp::Idle` / `Asleep`);
   - else dim `✓`: every cook accepted, or none.
4. **Below the strip** only the picked item's tree, at depth 0: a tenant's sous row (chip,
   `● N`, title) and everything under it; the chef's row, its commis and its jobs row (no
   tenants). Folds, focus, selection, `n` / `N` work as in the tree mode within it.
5. **Picking**: a click on an item, or `[` / `]` (previous / next, wrapping). The pick is
   kept in `tui.toml` (`strip_pick`, a tenant id; unset is the chef); a hidden or unknown
   tenant falls back to the chef. Picking selects the item's top row. `n` / `N` jump across
   tenants: a row in another tenant moves the pick there.
6. **Board settings** (`,` on any tab; a dialog over the board):
   - tenants in the strip: short / full (`tenant_style`);
   - columns in the table (2026-12-15, moved from the brigade's top bar segments):
     `[x] progress  [x] ctx  [ ] model  [x] $  [x] tok`, `←→` pick, space or a click shows /
     hides (`cols`);
   - the tenants' order: a list (number, chip, title, id, group), `↑↓` select,
     `shift+↑↓` (or `K` / `J`) move; `tenant_order` in `tui.toml`. Tenants missing from it go
     last in config order; ids no longer configured are dropped on save.
   - Tab / ↑↓ move between the style, the columns and the list; space or a click picks the style; ⏎
     saves (and persists the toggles), esc cancels; the mouse clicks the radios, the `↑` `↓`
     buttons, `save`, `cancel`.
   - The order holds in the brigade (tree, one level, strip, cards); the pass, history and
     inspector keep theirs.
7. **Cards back**: `v` table / cards, `c` style A / B / C, as before 2026-12-13, with the
   view and card style segments. Focus filters the table only; in one level the cards show
   the level in their breadcrumb, not as a card.

## Not

- No new ledger state (no migration). `title` is a new optional `kitchen.toml` field.
- The strip does not replace Herdr's sidebar roll-up (the board's own report stays).

## Calls made by Claude

- `✓` is dim, not green, so it does not read as the green `○`.
- The full style shows the title alone on the chip, no summary (the author, 2026-12-14).
- The order is a board setting (`tui.toml`), not `kitchen.toml`: it is a view preference.
- Keys: `[` / `]` for the strip, `,` for settings (both free on the brigade tab).
