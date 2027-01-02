# The board

The TUI in the `kitchen` tab of the `orcha` workspace.

`kitchen ensure` opens a `kitchen` tab in `orcha` running `kitchen tui`; the plugin action
"Kitchen: open board" focuses it. A running board holds `.state/board.lock`; when the recorded
board pane holds no board (Herdr restores the tab as a bare shell after a restart), `ensure`
and "open board" close that pane and open a new board. In Herdr's sidebar the board is the
agent `kitchen`, red with `N on the pass` while questions wait; with `kitchen` on `PATH`,
Herdr restarts it itself after a restart. The board reads the ledger and Herdr once a second and runs
every action through the same functions as the CLI, so it works (with a red "bus down" banner)
even when the bus is not running.

| Tab | What |
|---|---|
| brigade | chef → tenants (sous) → cooks → commis, as a table with a block per tenant (below); all levels, or one level at a time like folders. `$` and tokens as own / subtree. What needs you stands out (below). The top bar's segments switch levels (`tree │ one level`), focus (`all │ needs you`); the settings (`,`) show or hide columns (`progress ctx model $ tok`); kept in `.state/tui.toml`. |
| the pass | every question waiting for you as a card, by tenant priority then age: the question with its own line breaks, what the asker's terminal showed before it, options and buttons to click, staffing plans with checkboxes. On a low screen the terminal gives way first, then the frames, then the question's end; every option stays. A queue longer than the screen scrolls after the selection, `↑ N more` / `↓ N more` count the rest. After the questions, the unread notices from `kitchen notice` (`◇`): information nobody waits on, so the tab counts them apart (`the pass 3 ◇2`). The text is markdown, a click opens a link; one button `Got it`, or the options it came with, and always a line to write back to the sender. Unread for `notice_remind` (4h), a notice turns amber and goes to the top. |
| orders | what you asked each sous for in chat, until you close it (below). |
| history | tasks newest first: status, $, tokens, context peak, retro, duration. |
| inspector | scheduled jobs per tenant: tenants with check counts (`✓ ▲ ✕ ?`), each job's kind, schedule, last and next run, verdict and the ladder step it reached, checks expanded under a job with several; the selected row's message, last runs, ladder, log, or its cook's thread. |

Keys: `↑↓←→` move (`←` folds then goes to the parent, `→` unfolds then goes to the first child;
in one level `←` goes up, `→` opens), `⏎` open level / go up / focus in Herdr, `Esc` clears the
filter, then goes one level up, `n` / `N` next / previous row that needs you, `F` focus, `a` jump
to the agent's question,
`m` message, `r` ask for a retro, `x` stop a cook, `S`/`M` on a tenant row start the sous /
switch autonomy, `A` on any row of a tenant (a cook too) assigns a task to its sous, `l` levels, `/` filter, `q` quit.
On the pass: `1-9` pick an option, `i` type an answer, `o` open in Herdr, `s` let the sous decide,
`z` snooze 30 min, `n` next; on a plan `1-9` toggle an item, space toggles all, `⏎` approves the
checked ones, `e` returns it with a comment, `x` rejects it. While your answer is on its way,
`◌ sending…` with the answer stands in place of the options; if it did not arrive, they come
back and the status line says why. On a notice: `⏎` got it, or `1-9` when it has options, `i` writes back,
`PgUp` / `PgDn` scroll its text, `o` opens the sender. On the inspector: `↑↓` job or
check, `←→` tenant, `r` run now, `p` pause / resume the job or the check, `P` the tenant, `a` ack
(stop paging), `⏎` open the run directory in Herdr. Its buttons do the same by mouse:
- `[‖ pause all]` (no key) stops every tenant and the chef;
- `[‖ pause <tenant> P]` stops one tenant;
- the selected row's `[↻ run now r] [‖ pause job p]` or `[‖ pause check p] [ack a]`.

A run you asked for shows until the bus takes it (its tick is 10 s): NEXT reads `◌ now`, or
`◌ after` when a run of the job is at work; the button reads `[◌ requested r]`; the log's top
line says when it starts. A paused job (or tenant, or all) refuses `r` with an error.

**Orders** are your requests to a sous in chat. The sous writes each one down and keeps its
state; it stands there, over restarts, until you close it. The strip on top picks a tenant or
`all`: a red dot needs your word, a blue one has an answer, an amber one moves. A row reads what
goes on (`cook 123 seo`, `waiting on Sam`, `answer ready`) and, for a big order, its plan
(`▰▰▰▱▱▱ 3/7`). No news for `order_remind` (4h; a day while it waits on somebody else): the row
turns amber with `no news 6h`, and the sous is reminded once. The picked order shows your words,
the state or the answer, the plan and the log.

- `↑↓` pick, `[` / `]` tenant, `v` list / cards, `d` details right / below (always below under 120
  columns); all kept in `.state/tui.toml`. `PgUp` / `PgDn` or the wheel scroll the details.
- `⏎` closes the order. Its answer is also a notice on the pass, and it is one thing: `Got it`
  there closes the order, closing the order reads the notice. `i` on that notice sends the order
  back to work with your text.
- `t` sends it to the tracker and off the board: at once if it has a task, else once the sous has
  found or made one.
- `u` undoes the last close or `t`. `i` writes to the sous about it, `o` opens the cook on it (or
  the sous).

Anywhere: `F5` (or a click on `F5 reload`) asks, then rebuilds and
restarts kitchen through the plugin's reload action. **`F1` shows every key.**

With the standard Russian ЙЦУКЕН layout, plain and Shift letter shortcuts use the same key positions:
`Shift+Ф` assigns a task, `ш` opens a message or answer, and `н` confirms a prompt (`y`).
Messages, task descriptions and filter text keep the characters you type.

Writing: a message, an answer, an assign and a plan comment open a box that word-wraps and grows
up to 8 rows (then scrolls). The thread ends in it; elsewhere it sits above the status line. `⏎`
sends, `Esc` cancels, the arrows, `Home`/`End` and `Ctrl+←→` move the cursor, `Ctrl+Z`/`Ctrl+Y`
undo and redo. `Shift+⏎`, `Alt+⏎` or `Ctrl+J` starts a new line in every box but an assign, where
it becomes a space (before Herdr 0.9.5 `Shift+⏎` and `Ctrl+J` may arrive as a plain `⏎` and send:
use `Alt+⏎` there). A dialog of an agent other than Claude Code gets the answer on one line. A
paste lands whole, with the same rule. The filter `/` stays a one-line input in the status line.

An image: `Alt+V` (or a paste with no text) in any box saves the clipboard's image under
`.state/images/` and puts `[image: <path>]` into the text; the agent reads the file. Saved images
are kept 7 days. The clipboard is read with PowerShell on Windows, `wl-paste` (Wayland) or
`xclip` (X11) on Linux, `pngpaste` on macOS.

Mouse: click a tab, a row or a question to select it; double click acts like `⏎`; click
an answer option to answer, a plan item to check it, the thread's input box to write (as `i`);
the wheel scrolls what is under it (over a subtask list, the list; over the brigade, its rows:
the selection stays, and the next key brings it back on screen). A click never does anything a key could not, except opening a subtask's link.
A click outside an open text box leaves it, keeps its text as a draft (`i` brings it back) and
does what it does anywhere, all at once; the filter `/` goes on filtering. To select and copy text
with the mouse press `y` first (in a box: `esc`, then `y`), and `y` or `esc` when done; or hold
Shift, if your terminal supports it.

**The agent thread.** Under the brigade, the selected agent's conversation: who wrote each turn
(`you`, `sous acme`, `chef`, `kitchen`; a turn typed in the agent's own pane shows as `you`), the
agent's answers and one line per tool call, newest at the bottom. A turn keeps its lines and its
markdown is drawn the way Claude Code draws it: `**bold**`, `` `code` `` in cook blue, headings,
`-` / `1.` items with a hanging indent, fenced blocks behind a guide bar and never reflowed; a
blank row opens where the speaker changes. Two or more tool calls in a row fold to one line
(`▸ 4 calls · PowerShell ×4 · last: …`): a click unfolds that run, `f` unfolds or folds them all.
A Codex agent's command has its own `▸`: a click shows its output (the last 40 lines, the exit
code first when it failed).
Select the chef row to talk to the chef. `i` (or `m`) writes to the agent, `t` switches the panel
between hide / half / full, `PgUp` / `PgDn` scroll. A waiting agent's question and its options sit beside the thread; a cook
whose task has subtasks gets a `tasks` tab there (`s` switches). The
thread is read from the agent's session file (Claude Code, Codex; any other agent shows its
pane's screen there instead); every prompt kitchen sends is logged with its
sender (`prompt` events) so the turns can be labeled.

**Tenant badges.** Each tenant gets a chip, a three-letter code on its own color, on its sous
row, on the pass and in history. The default code comes from the id (`acme` → `ACM`,
`bot-c` → `BTC`, `market` → `MRK`); override per tenant in `kitchen.toml`: `badge = "ACE"`,
`color = "#f2a65a"`.

**Tenant groups.** `group = "work"` in a `[[tenant]]` puts it in a group. The brigade tab's top
bar shows one segment per group (config order); a click, or `g` then `1`…`9`, hides or shows
that group's tenants in the brigade; `g0` shows them all. Only the brigade is
filtered: the pass, history, the inspector and the totals keep every tenant, and a hidden
tenant keeps working. The choice is kept in `.state/tui.toml`.

**Tenant blocks.** In the table a tenant's rows have a bar in its color down the left edge, and
an empty line stands around a tenant with open rows. Its own row counts its cooks by state
(`● 1 needs you · ● 2 working · ○ 1 to accept · ✓ 2 accepted`; to accept means said done, the
sous has not accepted it yet) and ends with its scheduled checks (`checks ✕ 2 ▲ 1`, `checks ◆ 31`
when all pass): a click on them opens the inspector on that tenant. On a narrow screen the
words go, the numbers stay. Cooks stand by state: needs you, failed, working, unread, then the
resting. Two or more resting ones fold into one row, `▸ 3 at rest ○ ACME-1 ✓ ACME-2`: a click,
`⏎`, `→` or `e` opens it. The cook you have selected stays out of it, and a filter shows every
match. The `inspector` row is there only while its question waits on you. Color means state: a
task number is in its state's color, an accepted `✓` dim.

**What needs you.** A row whose agent waits on your answer (a question on the pass not handed
to the sous, or a blocked pane), or an inspector row with a check question on the pass, gets a
red bar on its left and a faint red background; the chef's row reads a red `● N`, a tenant's
`● N needs you`. Rows where nothing works or waits are dim. A folded tenant's row also carries
its progress summed and its largest context. `n` / `N` jump to the next / previous
row that needs you, unfolding (or drilling) to it. **Focus** (`F`, `all │ needs you`) keeps only
those rows, their parents and every tenant (a calm one folded to its summary); with none, it
reads `nothing needs you`. **One level** works like folders: the first row is the level itself
(the chef on top, the tenant inside it, `▴`), `⏎` or a double click on it goes up, on a child
with children goes in; the table's header line reads the path (`orcha › acme`).

**Tenants in a strip.** `l` cycles `tree` → `one level` → `tenants` (also the top bar's
segments). In `tenants` the chef and every shown tenant are tabs in one line, the picked one lit
with a thick bar under it, each with a dot that rolls up its agents: red, something waits on you; amber, an agent works;
blue, a finish nobody has read; green `○`, a cook rests without acceptance; `✓`, every cook
accepted or none. Below it only the picked one's tree (the chef's: itself, its commis, its jobs).
`[` / `]` or a click picks; `n` / `N` pick the tenant they jump into. The table view only; the
cards draw it as the tree.

**Cards.** `v` switches the brigade between the table and cards (back since 2026-12-14 for a
trial), `c` the card style A (outline) / B (detailed) / C (state-colored); `card_style` in
`kitchen.toml` is the default style, a tenant's `about` the line under its card's title.

**Settings** (`,` on any tab): the strip's tenant style, short (`● MRK`) or full (the title on
the chip, `● Marketplace`: `title = "Marketplace"` in the `[[tenant]]`, default its id), and the
tenants' order in the brigade (`shift+↑↓` or `K` / `J` move one; tenants not in the order go
last). `⏎` saves to `.state/tui.toml`, `esc` cancels.
