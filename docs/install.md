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
