# Development

```sh
cargo test                                        # unit tests (FakeHerdr, in-memory ledger)
herdr --session kitchen-lab server                # isolated Herdr session for live tests
HERDR_SESSION=kitchen-lab cargo test --test lab -- --ignored --test-threads=1
```

**Rebuild and restart** (a local checkout): `scripts/reload.ps1` (Windows) or
`scripts/reload.sh`, also the plugin action "Kitchen: rebuild & restart".
- It builds the release into `target/reload` while the kitchen keeps working; a failed build
  changes nothing.
- Then `kitchen shutdown --maintenance`, a swap of `target/release/kitchen(.exe)` (the old one
  is kept as `.old`), `kitchen ensure --after-maintenance --wait 60`, and `kitchen
  install-skills` (every tenant gets the skills of the new exe; a running sous or chef whose skill changed is told to read it again; a cook keeps the copy it read).
- The chef, the sous and the cooks keep their panes and sessions. Scheduled checks cut short by
  the restart end `UNKNOWN` ("maintenance") without reactions and run again when next due.
- There is no rollback after the swap: the new exe may migrate the ledger.
- Herdr has no menu for plugin actions. Run it from the board (`F5`), or bind a key in Herdr's
  `config.toml`:

  ```toml
  [[keys.command]]
  key = "prefix+shift+k"
  type = "plugin_action"
  command = "herdr-kitchen.reload-windows"   # reload-unix on Linux/macOS
  description = "kitchen: rebuild & restart"
  ```

  You can also run `herdr plugin action invoke reload-windows --plugin herdr-kitchen`.
- Each reload build is numbered: the version gets a fourth part (`0.2.0.17`, from
  `target/build-number`), shown in the board's footer and `kitchen --version`. A plain
  `cargo build` has none. Both lead with the ledger schema the exe migrates to, the build
  staying the last number: `kitchen ledger v17 · 0.2.0.17`; an exe with a higher schema
  migrates the live ledger on its first command, after which an older exe refuses it.
- Every step prints `step <name>: ok|failed (<code>)` and lands in `target/reload.log`; the
  action shows the result as a Herdr notification.
- The first reload from an exe without `shutdown` closes the single pane of the `bus` and
  `kitchen` tabs of `orcha`. It refuses a split tab or a pane running an agent session. On
  Linux/macOS, close those tabs by hand once; the reload continues once the bus lock is free.

Lab tests refuse to run unless the resolved socket belongs to the `kitchen-lab` session. For
manual experiments also point `KITCHEN_HOME` at a throwaway home: the lab socket alone does not
isolate the ledger, and a lab bus on your real home would close every live agent it cannot see.

Releases: pushing a tag `v<version>` (matching `Cargo.toml`) runs `.github/workflows/release.yml`,
which publishes Windows x64, Linux x64 and macOS arm64 binaries with SHA-256 files.
`scripts/fetch-or-build.*` (the plugin's build step) downloads the one for the installed version
and falls back to `cargo build --release` on any miss.

Screenshots: the README's images in `docs/img/` are the real board drawn on demo data
(`src/tui/view/shots.rs`). After a UI change, regenerate them:

```sh
cargo test --lib tui::view::shots -- --ignored
```
