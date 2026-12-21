# Kitchen: the language of the pass

Date: 2026-12-03. Status: built on `main`; not yet seen live.

## Problem

The author reads the pass in Russian but its questions came in English, from two sources:

1. **Agents' texts.** A sous's `kitchen jobs report --note` becomes the question text as is.
   Only the cook's brief had a language rule ("the language the human writes in"); the sous
   skill had none, and the sous, reading English skills and prompts, wrote English.
2. **Kitchen's own texts.** Escalations ("check `x` is FAIL 1 time(s) in a row"), untriaged
   WARNs, "fix did not hold", the report question's head, and every option ("Ack: stop paging,
   keep watching", "Run the check now: a PASS closes this") were English literals.

## Decision

`language = "ru" | "en"` in `[defaults]` and per `[[tenant]]` (the tenant's wins). Unset keeps
today's behaviour: kitchen writes English, agents follow the human.

- **Kitchen's texts** (`src/lang.rs`, `Lang`): every pass question kitchen opens for a tenant
  and its options are written in `Config::lang(tenant)`. A question keeps the language it was
  opened in; answers go by option number, and the one label kitchen matches ("run the check
  now") is recognised in every language.
- **Agents:**
  - the cook's preamble rule 7 is rendered from `Lang::agent_rule`: the language by name, and
    which texts it covers (chat, `AskUserQuestion`, `jobs report --note/--fix`,
    `jobs triage --why`, summaries);
  - `kitchen status` opens with `language: <Name> (write everything the human reads in
    <Name>)` for the caller's scope (a tenant's agent: the tenant's; the chef and the human:
    the defaults');
  - the sous and chef skills get a Language section that points at that line (skills are
    static files copied by `install-skills`; status carries the per-tenant value, also to a
    resumed agent).
- **English stays** for what the model reads (briefs, prompts kitchen sends), files, the
  ledger's own markers (a report note keeps `\nFix: `) and the board's labels and hints.

## Not chosen

- Claude Code's `language` setting through `agent_settings`: its system prompt line also asks
  for code comments in that language, against the repositories' rules.
- Translating the TUI: not asked; the board's chrome is short and fixed.

## Not yet

- Seen live (the author's reload; no ledger migration).
- The sous skills in the tenants' repos need `kitchen install-skills --tenant T`.
