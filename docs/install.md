# Install

Most people let a coding agent do this: see [`SETUP.md`](../SETUP.md). This page is the manual way and what the agent does under the hood.

## Requirements

- Herdr ≥ 0.9.4 with the integration of the agent you run installed (`herdr integration install
  claude`, or `codex`).
- A Rust toolchain only when no release binary exists for your platform and version: the build
  step downloads the prebuilt binary first and falls back to `cargo build --release`.
- Claude Code (`claude`) or Codex (`codex`) on `PATH`, logged in.

## Install

```sh
herdr plugin install <owner>/herdr-kitchen     # or, for a local checkout:
cargo build --release && herdr plugin link /path/to/herdr-kitchen
```

Point the plugin at your **kitchen home**: a private directory with your tenants. Put this in the
plugin config file (`herdr plugin config-dir herdr-kitchen` prints its folder):

```toml
# config.toml
home = "/path/to/kitchen-home"
```

`KITCHEN_HOME` overrides it. A plain shell finds the home through the same file in Herdr's
default plugin config directory. Runtime state (ledger, bus lock, briefs, retros) lives in
`<home>/.state` (override: `KITCHEN_STATE_DIR`), so plugin hooks, kitchen's panes and your shell
share one ledger.

## The Herdr build kitchen works best with

Kitchen runs on the official Herdr. It works best on a patched build of it, until these changes
are in an official release:

| Change | Where | On the official build |
|---|---|---|
| The server reads busy shells off one shared process snapshot ([#6577](https://github.com/herdrdev/herdr/issues/6577), [#6278](https://github.com/herdrdev/herdr/issues/6278)) | Windows | CPU use grows with every agent: ten agent panes took about 38 % of a core, patched 7 % |
| Busy panes are drawn on time ([#1134](https://github.com/herdrdev/herdr/issues/1134)) | Windows | a frame each 31 ms instead of 16, so the board feels slower |
| API requests are answered at once ([#4572](https://github.com/herdrdev/herdr/issues/4572)) | all | now and then a request waits 100 ms |
| `pane.mark_seen`: a finished turn is marked seen without moving the focus | all | reading a thread on the board moves Herdr's focus to the agent's pane for 150 ms and back |

Nothing else differs: kitchen notices a missing `pane.mark_seen` by itself.

The patched build is an unofficial fork, [Cosolom/herdr](https://github.com/Cosolom/herdr)
(branch `kitchen`). Its [releases](https://github.com/Cosolom/herdr/releases) have a Windows x86_64
zip and the steps to put it in and take it out; on Linux and macOS build the branch. `herdr
--version` ends in `-kitchen<N>` on it, and `herdr update` replaces it with the official one.

## Good to know

- **Isolation:**
  - Every ledger row carries its tenant, and cooks start inside their tenant root.
  - The chef sees tenants only through `kitchen status`.
  - Keep tenant-specific facts out of your global `~/.claude` memory, or they leak into every
    tenant's sessions.
- **Windows:** manifest entries go through `scripts/run-kitchen.ps1`, because Herdr cannot spawn
  relative commands there.
- Agents run with your permissions. Kitchen does not sandbox them.
- **Restarts:** closing the board or the bus loses nothing; the ledger holds the state. Herdr
  restores panes with the same ids and resumes their Claude sessions. An agent whose pane came
  back without Claude shows as `◌ asleep`; writing to it (or `kitchen wake`) resumes its own
  session in its own pane. `kitchen ensure` starts the bus and the board, never agents.
