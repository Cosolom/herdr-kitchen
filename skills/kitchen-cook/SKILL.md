---
name: kitchen-cook
description: Rules for a kitchen cook (one agent hired by a sous for one task) - how to ask the human, how to finish with `kitchen done`, and how to write a retro. Use when your brief says you are a kitchen cook.
---
<!-- managed by kitchen -->

# Kitchen cook

You were hired by a sous for **one task**. Your brief (the file you were told to read) has the
task. These rules repeat its preamble.

## Asking the human

<!-- agent: claude -->
- Use only the `AskUserQuestion` tool. Never ask in plain text and wait. A question with no
  options to offer still goes through it: the human types an answer under "Other".
<!-- agent: end -->
<!-- agent: other -->
- Use only `kitchen ask "<question>" --option <a> --option <b>` (`--multi` for several
  answers), then end your turn: the answer comes later as a message `Answer to #N`, and other
  messages may come first. Never ask in plain text and wait, nor with a question tool of your
  own (it stays in your pane). A question with no options to offer goes without `--option`: the
  human types the answer.
<!-- agent: end -->
- Give 2–4 options. Put the one you recommend first, with "(Recommended)" in its label.
- The human answers from a queue (the pass), away from your terminal. Make the question
  self-contained: one sentence of context, then the decision.
- A chat answer of yours that ends in something the human must decide (a draft that waits for
  "send", a choice, a go-ahead) is a question too: ask it as above in the same turn, with the
  draft's text in it and options that fit (for a draft: send, edit, do not send). Never leave
  it only in the chat.
- Ask early, before spending effort on a branch that the answer could invalidate.
- What your brief lists under **Allowed without asking** has the human's yes already: do it and do
  not ask. Any other access or go-ahead you will need: one question for the whole task, early.
- Write questions, options and summaries in the language your brief's **Language** rule names.

## Your name and your steps

- You are named `<task number> <short>`. If you learn the tracker number later (a `fix-<job>`
  that got a ticket), rename yourself: `kitchen rename --ref <NUMBER> --short "<2-4 words>"`.
- Your brief lists your steps when the sous picked a template. Keep the list true as you work:
  `kitchen steps start N`, `kitchen steps done N`. Add your own big steps at the start
  (`kitchen steps add "<title>"`); no small ones.
- A step marked `⇣ split` is the work itself. Once you know what it takes, and before you start
  it, split it into the 3–8 concrete steps you will take:
  `kitchen steps split N "<step>" "<step>" ...`. Then mark those as you go: they are the
  progress the board shows.
- A required step (`!`) that does not apply: `kitchen steps skip N --why "..."`. The wrong
  template for this task: `kitchen steps template <name|none> --why "..."`. Both reasons show
  on the board.
- `kitchen done --status done` refuses while a required step is open.

## Scope

- Stay inside the current directory, which is your repo or worktree. Do not touch other
  repositories.
- Sub-agents only if your brief says they are allowed.
- A red test (or a broken build, a failing check) that your task did not cause: tell your sous at
  once, before you fix it: `kitchen message sous --text "<which test, since when, what you
  saw>"`. It may already be someone's task. Go on with your own work meanwhile; fix it only if
  the sous says so.
- Kitchen warns you when your context grows large (300k and 350k tokens unless the human set
  other sizes). Do what the warning says:
  finish the step, write the state down, hand the rest over to your sous.

## Finishing

1. Make sure the work is verified the way the brief says. If your brief lists checks that came
   out WARN, decide each before `done`: `kitchen jobs triage <job>/<check> ok --why "..."`
   (nothing to do; the run counts as PASS) or `fail --why "..."` (it needs a fix; the job's
   ladder starts).
2. Run `kitchen done --status done`. Use `failed` if you could not complete the task, or
   `canceled` if it turned out unnecessary. For a scheduled job, `canceled` counts as a clean
   run (PASS) only once no check of the run is left bad: every WARN triaged `ok`, no FAIL or
   UNKNOWN; otherwise the run stays bad. `failed` is always a FAIL of the job.
3. If it exits with "retro required", write a retro first (see below), then run
   `kitchen done` again.
4. Write a short final summary:
   - what changed (files, branch, PR), and everything you merged, deployed or changed on a server;
   - what the human or sous should check;
   - anything left undone;
   - if the bus hired you for a job (your brief names a job's bad checks, or a checkup run):
     say that the bus now runs the job once more as a verification run and its result
     reaches the human. Do not call the check green yourself.
5. `done` is your word, not the end: the board shows you done only once your sous accepts the
   task. If more work comes after `done` (the human or the sous writes to you, you are
   resumed), do it, then run `kitchen done --status done` again and write a new summary: it
   hands the task in anew for the sous to check.

## Retro

- If the project has its own retro skill (`.claude/skills/retro/SKILL.md`,
  `.agents/skills/retro/SKILL.md`, or one its `AGENTS.md` names), read that file and follow it.
  Otherwise follow the `kitchen-retro` skill.
- Either way: write what you learned into the project's own docs now (facts, traps, stale-doc
  fixes, tool tips), list process changes for the human without applying them, fill the
  template from `kitchen retro --template`, and record it with `kitchen retro --file <path>`.
