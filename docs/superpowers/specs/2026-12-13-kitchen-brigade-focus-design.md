# Brigade: one tree, focus on what needs you, folders in one-level mode (2026-12-13)

## Why

The author tried the card view and found it inconvenient. The table (the tree) stays and
gets the work. In the tree, the eye does not find where the author's reaction is needed:
since the `STATUS` column went (2026-12-08), the red `● N waiting` a parent carried is drawn
only on the cards. `Node::waiting_below` is still computed but not shown. A waiting cook is
found only by unfolding its tenant and spotting a red glyph.

## Goals

1. **No cards.**
   - Remove the card view: `View`, `Style`, the `v` and `c` keys, the top bar's view and
     style segments, `src/tui/view/cards.rs`, `card_rows`, and the card branches of
     navigation and tests.
   - Remove the `Cards`, `CardsB` and `CardsC` artboards.
   - An old `.state/tui.toml` with `view` or `style` still loads; the fields are ignored.
2. **What needs you stands out (always on).**
   - A row *needs you* when:
     - an agent waits on the author (`Disp::Waiting`: a question on the pass not
       delegated to the sous, or a blocked pane); or
     - a check question (an escalation or a sous report) of the tenant is on the pass, not
       delegated. In that case the tenant's inspector row needs you.
   - Such a row gets a red bar `▌` at its left edge and a faint red wash over the whole row
     (`#2c2030`; the selection's cream bar and background win while it is selected), and its
     name and title in full brightness.
   - Calm rows (`Idle`, `Done`, `Asleep`, an inspector whose checks all pass; a tenant row
     only when nothing under it works or waits) are drawn dim. `Working` rows stay as they
     are. The selected row is never dim.
   - A parent with something below that needs you shows a red `● N` right after its chip or
     name, open or folded, where N is the number of rows that need you below it. The chef row
     shows the total.
   - `n` / `N` select the next / previous row that needs you, in tree order, wrapping around.
     A folded ancestor unfolds on the way; in one-level mode the drill moves to the row's
     parent. The same letter steps through the pass on the pass tab.
3. **Focus mode (a toggle).**
   - A bar over the brigade table (canvas `Main`) holds the levels segment `tree | one
     level` (`l`), the focus segment `all | needs you` (`F`, as the inspector's `all |
     problems`) and, in one-level mode, the path (`orcha › acme`). The state is kept in
     `.state/tui.toml` (`Toggles::focus`).
   - In focus mode every tenant row carries the full summary (goal 4), folded or not: its
     calm cooks are hidden. A row's caret follows its real children.
   - On: the tree keeps the rows that need you and their ancestors, and every tenant row.
   - A tenant with nothing for the author is one folded row with its summary (goal 4).
   - The chef row stays on top.
   - With nothing anywhere, under the tenants: `nothing needs you`, dim.
   - Unfolding a tenant by hand in focus mode shows only its rows that need you. To see the
     rest, switch to `all`.
4. **A folded tenant tells its state.**
   - A folded tenant row (all levels, or a tenant row shown in one-level mode) reads, after
     its chip:
     `● 1 waiting · 2 working · 1 done · 3 idle · ✕ 1 fail`
   - Each part takes its state's color, a zero part is left out, and `no cooks` stands when
     there are none.
   - `done` counts cooks done and not accepted (`○`); accepted ones (`✓`) count as idle.
   - `✕ N fail` / `▲ N warn` come from the inspector row's checks (acked ones left out).
   - The right-hand columns roll up the tenant's cooks:
     - PROGRESS: the sum of done / total over cooks that have progress;
     - CTX: the largest context among its agents;
     - MODEL: blank;
     - $ and tokens: own / subtree, as now.
   - An open tenant row keeps today's summary (`1 on the pass · 3 cooks`), plus the red
     `● N`.
5. **One-level mode as folders.**
   - The first row is the level itself: on top, the chef (or the kitchen root); inside a
     tenant, the tenant's row with its folded summary (goal 4); inside a cook, the cook.
   - Its caret is `▴`, and below it the children are drawn one step in.
   - `⏎` or a double click on that row goes one level up and selects the node we came
     from. On the top level, `⏎` on the chef row opens the chef's thread, as in all levels
     (there is no level above).
   - Backspace, Esc and `←` go up as now. `⏎`, a double click or `→` on a child with
     children goes in.
   - The chef is selectable in one-level mode (it is not today).
   - The footer's `⏎` hint says what it does on the selected row: `up a level`, `open`, or
     `focus in herdr`.

## Non-goals

- Sorting the tree by urgency: rows would move under the cursor.
- Changing the pass tab or the side pass.
- New ledger data. No ledger migration: all of this comes from the model the board already
  has.

## Anti-goals

- A row that needs the author is hidden or drawn dim (in any mode, under any fold).
- Focus mode hides a tenant entirely: the author loses the count of tenants.

## Approaches considered

- **A. Highlight, always on** (red bar, dim calm rows, `● N` on parents, `n` / `N`).
  It keeps the whole tree in view.
- **B. Focus mode** (`all | needs you`): only what needs the author plus folded tenants.
  It is quiet, but the overview is gone while it is on.
- **C. Sort by urgency.** Rejected: rows jump with every change.
- **Picked by the author: A and B together.** A is always on; B is for a crowded day.

## Constraints

- **UI changes start in the canvas.** Done 2026-12-13: the `Main` artboard has the
  highlight, `● N`, the summaries, the brigade bar and a `view` prop (`tree`, `tree ·
  tenants folded`, `focus · needs you`, `focus · nothing waits`, `one level · top`, `one
  level · acme`); a click selects a row, a second click on it acts as ⏎. The card artboards
  are gone.
- TDD with `FakeHerdr` and the in-memory ledger; `cargo test`, `cargo clippy --all-targets`.
- Docs: `docs/design/README.md` (the artboards table), `AGENTS.md` status, the help screen
  (`F`, `n` / `N`; drop `v` and `c`).

## Calls made by Claude (check these)

- What "needs you" means (goal 2). Delegated questions and the sous's own work do not count.
- The focus key is `F`: `f` already folds tool runs in the thread.
- In focus mode, a hand-unfolded calm tenant shows only its rows that need you (none).
  Seeing the rest means switching to `all`.
- `done` in the summary means not yet accepted: that is the state the author may act on.
- An open tenant keeps its short summary. The full summary is for folded rows and the
  one-level header row only.

## Left to the builder

- How a check question on the pass maps to its tenant's inspector row (the question's kind
  and tenant).
- Where `● N` sits when the flow column is narrow: clipping must keep it, since it is the
  point of the row.

## Changes after implementation

- The levels and focus segments sit in the board's top bar beside the column segments (as
  the plan has it), not in a bar of their own over the table; the one-level path reads in
  the table's header line in place of `AGENT · TITLE`. The canvas keeps its own bar.
- The ⏎ hint is the thread header's: `⏎ up a level`, `⏎ open`, else `⏎ open in herdr` (the
  board never said `focus in herdr`).
- A folded tenant without a sous ends its summary with `· not started`: its title (`sous not
  started (S to start)`) gave way to the summary.
- In focus mode a calm tenant stays folded even if unfolded by hand (`▸`): its rows that need
  you are none, so nothing would show under it.
- In one-level mode, hiding a group or leaving a level lands on the top level's head (the
  chef row) when the old selection is gone.
