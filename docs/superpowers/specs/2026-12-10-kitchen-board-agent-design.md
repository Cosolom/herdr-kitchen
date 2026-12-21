# The board as a Herdr agent (2026-12-10)

## Why

After a Herdr restart the author found no board: Herdr restored the board's tab as a bare
shell with the same pane id, and the startup `ensure` read it as "board already open" (fixed
the same day with `.state/board.lock`). The author also wants kitchen in Herdr's sidebar like
any agent: one row that turns red while questions wait on the pass, one click to the board.
Each restart also left a dead `bus` tab in `orcha`.

## Spike (kitchen-lab, 2026-12-10, Herdr 0.9.5-preview)

- `pane.report_agent` from source `kitchen` on the board pane (a shell, not Claude) is
  accepted: the pane reads `agent = kitchen`, the sidebar's agents list shows `orcha ·
  kitchen`, `blocked` gives a red dot and rolls `orcha` up to red; a click focuses the board.
- `resume_argv = ["kitchen", "tui"]` is stored in `session.json` (`agent_resume`); after a clean
  `server stop` and start Herdr ran it and the board came back (it held `board.lock`). The
  schema requires a plain command name first. After a killed server the pane was not restored;
  `ensure` opened a new board.
- The reported agent does not survive a restart: the board reports again when it starts.
- The sidebar's text after the agent name is the terminal title, not the metadata `title`.

## Design

- **The board reports itself.** From its refresh thread, when it runs in a Herdr pane
  (`HERDR_PANE_ID`): `pane.report_agent` with `agent = "kitchen"`, state `blocked` while the
  pass holds questions for the human (`Model::pass`), else `idle`; message `N on the pass`.
  It reports on start, whenever N changes, and at least once a minute (Herdr may have lost it).
  A failed report is ignored (the board works without Herdr).
- **Resume.** `resume_argv = ["kitchen", "tui"]` only when `kitchen` on `PATH` is this very exe;
  otherwise none (then `ensure` reopens the board, as before).
- **Title.** The board sets its terminal title to `N on the pass` (empty when none), which the
  sidebar shows after `kitchen`.
- **Dead bus tab.** `ensure` with no bus holding `bus.lock` closes the recorded bus pane if the
  bus once started in it (`bus.json` has its pid) and the pane is kitchen's (no agent session,
  no ledger agent), then opens the new bus tab as before. A pane `ensure` launched whose bus has
  not started yet is left alone.

## The state of all agents (2026-12-11)

The author wants the `kitchen` row to say what kitchen as a whole needs, the way Herdr rolls
up a workspace. The board reports one state from the pass and the Herdr states of kitchen's
agents' panes (chef, sous, cooks, commis; never its own pane or a non-kitchen pane):

- `blocked` (red): a question on the pass, or an agent's pane blocked;
- else `working` (amber): an agent works;
- else `done` (blue): an agent finished and nobody has looked at its pane since;
- else `idle`.

Message and terminal title: `2 on the pass · 3 working · 1 done` (`N waiting` for blocked
panes when the pass is empty), empty parts left out. It reports on a change of any count, and
not at all while the Herdr snapshot is stale (no pane states: it would read idle). Not yet
seen live: whether Herdr takes a reported `done` and keeps it until the user looks.

## Not done

- The bus as a Herdr agent with resume: it would race the startup `ensure`, which starts the
  bus anyway.
- No canvas change: nothing in kitchen's own screens changes.
