---
name: kitchen-retro
description: Retro for a kitchen cook before closing its task - write what the session learned (facts, traps, stale-doc corrections, tool tips) into the tenant's own docs now, list process changes for the human to approve, and record the report with `kitchen retro --file`. Use when `kitchen done` says "retro required" or the sous / human asks for a retro, and the tenant has no retro skill of its own.
---
<!-- managed by kitchen -->

# Kitchen retro: write back what this session learned

Adapted from the `retro` skill of the acme tenant (itself adapted from mattpocock/skills
`engineering/retro`). Everything written into files is English.

**Goal:** the next cook finds in one search what this session spent tokens discovering.

Two kinds of output, applied differently:

| Kind | What | How |
|---|---|---|
| **Knowledge** | new facts, traps and dead ends, corrections of stale docs, tool tips | write and commit **now**, no confirmation |
| **Process** | new checks or linters, review rules, anything loaded into every session (`AGENTS.md`, `CLAUDE*.md`), skill changes, memory edits | **list only**: the human approves them from the retro report |

**The tenant's own retro first.** If the project has a retro skill (`.claude/skills/retro/`,
`.agents/skills/retro/` or one its `AGENTS.md` names), read that file and follow it instead of
this one; only step 6 (record) below always applies.

## 1. Source

- This session: from your context. Do not read the transcript.
- After a compaction: `rg` your transcript for the topic (`~/.claude/projects/<slug>/*.jsonl`,
  slug = working dir with `:\` and `\` → `-`); never read it whole.

## 2. Harvest knowledge

Walk the session and list every candidate:

- **Facts:** accounts, owners, prices, vendors, where a setting or record lives, who uses what.
- **Traps and dead ends:** something that failed or misled, with the symptom (the error text or
  the wrong assumption) and the fix.
- **Corrections:** a doc statement the session proved wrong or stale (an `open` item now done, a
  wrong owner, a moved file). Fix it in place.
- **Tool tips:** a flag, query or invocation that saved a detour.
- **Inventory:** the session added a domain, host, app, service, cron job or daemon: besides
  its own page it must appear in every cross-cutting list the tenant's docs keep (sites,
  services, hosts, monitoring, backups). Check each list; a missing monitor or backup is not a
  doc fix: name it as a follow-up in the report.

Skip:
- what only mattered to this task (it goes in the task's tracker comment or final summary);
- secrets and passwords (where they live is fine, the value never);
- anything already written down: grep first, update instead of duplicating.

## 3. Route

- **Only this tenant's docs.** Never write into another tenant's repository or into kitchen's
  home, and never carry one tenant's facts to another.
- Follow the tenant's `AGENTS.md` and docs authoring rules: one fact in one place, the owning
  doc, short pages.
  - Reference fact → the owning doc.
  - Procedure or tool tip → the owning runbook or skill (a skill edit is a process item).
  - A trap tempting `AGENTS.md` → a doc instead; `AGENTS.md` gets at most a pointer, and only
    as a process item.
- If the tenant keeps docs in a separate docs repository, write there, following that repo's
  rules.

## 4. Findability test

For each item write the query a future agent would run (the error text, the vendor or brand
name as people say it, the site or task code) and run it:
`rg -i --hidden '<query>' <docs dirs> AGENTS.md`. No hit → add that word to the entry.

## 5. Process candidates (do not apply)

Look for:
- **Navigation:** long hunts for a file, command, server or credential → a pointer in a doc.
- **Automated checks:** a mistake a check would catch (look for an existing unwired one first).
- **Review rules:** mechanical → a deterministic check; judgement → the repo's review guidance.
- **Steering bloat:** always-loaded instructions that are oversized, duplicated, stale or
  change nothing.
- **Tool economy:** expensive or flaky calls (huge outputs, repeated fetches) → a script or a
  narrower query.
- **Information access:** logs, read-only DB or API access you lacked.
- **Kitchen itself:** the brief, the cook skill or kitchen commands slowed you down → say what
  and where.

## 6. Commit and record

1. Commit the knowledge edits by the repository's rules (in a cook worktree: on your branch;
   follow the repo's push and PR rules, do not invent new ones). Stage only your paths.
2. Write the report to a file from the template (`kitchen retro --template`):
   - table **finding → file → query that finds it**;
   - the commit (hash, branch, pushed or not);
   - process candidates, most severe first: what happened (evidence), the proposed change, the
     exact target file;
   - time and cost: wall time, notable token sinks.
3. Record it: `kitchen retro --file <path>`. Then run `kitchen done` again.
