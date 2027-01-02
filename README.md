# Kitchen

**Run many projects with AI coding agents at once, and answer all of them from one place.**

Kitchen is a plugin for [Herdr](https://herdr.dev), the terminal workspace for agents. You tell
an orchestrator what to do; it hires one Claude Code session per task, keeps them apart by
project, and brings every question they wait on to a single queue.

![The board: three projects, their cooks, a question waiting on the pass, and a cook's thread](docs/img/brigade.svg)

## The problem

Once you run more than a handful of agents, the agents are not the hard part. You are:

| Without kitchen | With kitchen |
|---|---|
| A dozen panes across projects; you click through them to find the one that stopped on a question. | Every question any agent waits on lands on **the pass**: one queue, ordered by project priority and age, with a notification. Answer it there; the key goes to the agent. |
| An agent finished an hour ago and nobody noticed. Another says "done" but left the tracker, the deploy or the tests behind. | A finish shows on the board at once and the project's orchestrator is told. It checks the work and **accepts** it; until then the cook reads "done, not accepted". Required steps (deploy, check, close the task) gate `done`. |
| You are the dispatcher: create the pane, write the prompt, pick the worktree, remember which task it was. | You give a task in a sentence. The project's **sous** writes the brief, hires a **cook** in its own tab and worktree, and names it after the task. You can open any cook and talk to it. |
| No idea what an afternoon cost, or which session is about to run out of context. | Cost, tokens, context and model per agent and per project; a daily budget per project stops new hires. |
| Checks you meant to run every morning, and alerts nobody follows up. | **Scheduled checks** per project, with a reaction ladder: the sous gets the failure first, you on the second, paging on the third; a fix is verified by running the check again. |
| One project's notes leak into another project's sessions. | Each project is a **tenant**: its own workspace, agents, skills and ledger rows. Nothing carries one tenant's data into another's agent. |

## How it works

```text
          you
           │  (one place: the board)
         chef ─────────────── orcha workspace
       ╱   │   ╲
  sous acme  sous nova  sous market ─── one per project (tenant), in its Herdr workspace
   ╱  │  ╲      │           │
 cook cook cook cook       cook ─────── one Claude Code session per task, in its own tab
                 ╲
            the pass ◀──── every question any of them waits on
```

- **chef**: one orchestrator above everything. Tell it what you want across projects.
- **sous**: one per project. Takes tasks, hires and closes cooks, checks their work.
- **cook**: one Claude Code session per task. Open it and talk to it any time.
- **the bus**: deterministic code, not an LLM. It watches Herdr, files questions on the pass,
  runs checks and keeps a SQLite ledger of everything.

![The pass: a question with its options](docs/img/pass.svg)

![The inspector: scheduled checks with a failing disk and a slow checkout](docs/img/inspector.svg)

## Install

**With a coding agent (recommended).** Give your agent (Claude Code, Codex, …) this repository
and say *"set up kitchen"*. It follows [`SETUP.md`](SETUP.md): a few questions in your
language, then it writes the config, installs the plugin and checks it.

**By hand:**

```sh
herdr plugin install Cosolom/herdr-kitchen
# then point it at a kitchen home and add your projects: docs/install.md
```

Needs Herdr ≥ 0.9.4 with its Claude Code integration, and Claude Code. Prebuilt binaries for
Linux x86_64 and Windows; elsewhere it builds with Rust. The official Herdr is enough; on Windows
above all kitchen works best with a patched one, until its changes are in an official release:
[what differs](docs/install.md#the-herdr-build-kitchen-works-best-with).

## Documentation

| Read | For |
|---|---|
| [Getting started](docs/GETTING-STARTED.md) | the roles, a first day, the keys that matter |
| [Install](docs/install.md) | manual install, the kitchen home, requirements |
| [Configuration](docs/configuration.md) | `kitchen.toml`: tenants, autonomy, language, agent settings, cook profiles, worktrees |
| [The board](docs/board.md) | tabs, keys, mouse, the thread, what needs you, notices |
| [On your phone](docs/phone.md) | answer the pass from a phone over Tailscale |
| [Cooks](docs/cooks.md) | names, steps, tracker subtasks, commis, staffing plans |
| [Scheduled checks](docs/inspector.md) | jobs, verdicts, the reaction ladder, triage |
| [Commands](docs/commands.md) | every `kitchen` command, `kitchen notice` (information for you, with a read receipt) among them |
| [Development](docs/development.md) | tests, the lab session, rebuild and restart, releases |

## Status

Used daily by its author on real projects, with Claude Code agents. Codex agents are new and not
yet proven in daily use; any other agent runs in a [plain mode](docs/configuration.md#agents).
Expect rough edges and a changing ledger schema.

## License

[MIT](LICENSE)
