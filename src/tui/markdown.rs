//! The text of a thread turn drawn the way Claude Code draws it, cut down to a cell grid
//! (canvas `ThreadText`): every source line keeps its row, one blank line stays between
//! paragraphs, `**bold**` and `` `code` `` lose their marks and get a style, headings are
//! bold cream, `-` / `1.` items hang their wrapped lines under their text, and a fenced
//! block sits behind a guide bar, its spaces kept and its lines cut hard instead of reflowed,
//! a `| table |` is a grid in guide lines whose cells wrap inside their columns, and a
//! `> quote` is italic behind a guide bar.

use ratatui::style::{Modifier, Style as St};
use ratatui::text::Span;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::tui::theme::{self, COOK, DIM, GUIDE, SOUS};

/// One drawn row: spans whose widths add up to at most the width asked for.
type Spans = Vec<Span<'static>>;

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub spans: Spans,
    /// Separator to restore before this row when copying across a line boundary.
    pub join: &'static str,
    /// Leading guide/continuation spans that are drawn but aren't part of the text.
    pub guides: usize,
}

impl Default for Row {
    fn default() -> Self {
        Self::from(vec![])
    }
}

impl From<Spans> for Row {
    fn from(spans: Spans) -> Self {
        Self {
            spans,
            join: "\n",
            guides: 0,
        }
    }
}

/// A run of text in one style.
type Piece = (String, St);
/// What wrapping never breaks: the pieces between two spaces (`kitchen stop` + `.`).
type Word = Vec<Piece>;

/// Renders kept by `render_cached`: many more than a thread holds (`thread::KEEP`), and
/// all dropped at once past that (a resize or another agent's thread starts it anew).
const CACHE_MAX: usize = 4096;

/// The text's hash, the width and the style; the entry keeps the text to tell collisions.
type CacheKey = (u64, usize, St);
type Cache = std::collections::HashMap<CacheKey, (String, std::rc::Rc<Vec<Row>>)>;

thread_local! {
    static CACHE: std::cell::RefCell<Cache> = std::cell::RefCell::new(Cache::new());
}

/// `render`, kept per text, width and style: the board draws its thread every frame, and
/// parsing hundreds of turns each time cost tens of milliseconds a frame.
pub fn render_cached(text: &str, w: usize, base: St) -> std::rc::Rc<Vec<Row>> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    let key = (h.finish(), w, base);
    CACHE.with_borrow_mut(|cache| {
        if let Some((t, rows)) = cache.get(&key)
            && t == text
        {
            return rows.clone();
        }
        if cache.len() >= CACHE_MAX {
            cache.clear();
        }
        let rows = std::rc::Rc::new(render(text, w, base));
        cache.insert(key, (text.to_string(), rows.clone()));
        rows
    })
}

/// `text` as rows of at most `w` columns, `base` the style of plain text.
pub fn render(text: &str, w: usize, base: St) -> Vec<Row> {
    let w = w.max(1);
    let mut rows: Vec<Row> = vec![];
    let mut fence = false;
    let mut blank = false;
    let lines: Vec<&str> = text.trim_end().lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        i += 1;
        if !fence && line.trim_start().starts_with('|') {
            // A table: this line and the `|` lines right under it.
            let mut block = vec![line];
            while i < lines.len() && lines[i].trim_start().starts_with('|') {
                block.push(lines[i]);
                i += 1;
            }
            rows.extend(table(&block, w, base).into_iter().map(Row::from));
            blank = false;
            continue;
        }
        if !fence && quoted(line).is_some() {
            // A quote: this line and the `>` lines right under it, drawn behind a bar.
            let mut inner = vec![quoted(line).unwrap_or_default()];
            while let Some(q) = lines.get(i).and_then(|l| quoted(l)) {
                inner.push(q);
                i += 1;
            }
            rows.extend(quote(&inner.join("\n"), w, base));
            blank = false;
            continue;
        }
        if line.trim_start().starts_with("```") {
            fence = !fence;
            continue;
        }
        if fence {
            rows.extend(code(line, w));
            blank = false;
            continue;
        }
        if line.trim().is_empty() {
            // One blank row between paragraphs, none before the first.
            if !rows.is_empty() && !blank {
                rows.push(Row::from(vec![]));
            }
            blank = true;
            continue;
        }
        blank = false;
        if let Some(h) = heading(line) {
            rows.extend(wrap(
                &words(&inline(h, base.fg(SOUS).add_modifier(Modifier::BOLD))),
                w,
                None,
                base,
            ));
            continue;
        }
        if let Some((lead, rest)) = item(line)
            && lead.width() < w
        {
            let pieces = inline(rest, base);
            rows.extend(wrap(&words(&pieces), w, Some((lead, DIM)), base));
            continue;
        }
        rows.extend(wrap(&words(&inline(line, base)), w, None, base));
    }
    rows
}

/// `> text` → `text`, `>` → `` (a quote's blank line).
fn quoted(line: &str) -> Option<&str> {
    let rest = line.trim_start().strip_prefix('>')?;
    Some(rest.strip_prefix(' ').unwrap_or(rest))
}

/// A quote's text drawn as Claude Code draws it: in italics behind a guide bar that runs
/// down its blank lines too.
fn quote(inner: &str, w: usize, base: St) -> Vec<Row> {
    let bar = |s: &'static str| Span::styled(s, St::default().fg(GUIDE));
    let mut rows = render(
        inner,
        w.saturating_sub(2),
        base.add_modifier(Modifier::ITALIC),
    );
    if rows.is_empty() {
        rows.push(Row::from(vec![]));
    }
    for r in &mut rows {
        let guide = bar(if r.spans.is_empty() { "│" } else { "│ " });
        r.spans.insert(0, guide);
        r.guides += 1;
    }
    rows
}

/// `## Title` → `Title`.
fn heading(line: &str) -> Option<&str> {
    let hashes = line.len() - line.trim_start_matches('#').len();
    let rest = &line[hashes..];
    (1..=6).contains(&hashes).then_some(())?;
    rest.strip_prefix(' ').map(str::trim)
}

/// A list item: its lead (indent, marker and a space; `*` and `+` drawn as `-`) and its text.
fn item(line: &str) -> Option<(String, &str)> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    let s = &line[indent..];
    let digits = s.len() - s.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let (marker, rest) = if digits > 0 {
        let after = &s[digits..];
        let rest = after
            .strip_prefix(". ")
            .or_else(|| after.strip_prefix(") "))?;
        (s[..digits + 1].to_string(), rest)
    } else {
        let rest = ["- ", "* ", "+ "].iter().find_map(|m| s.strip_prefix(m))?;
        ("-".to_string(), rest)
    };
    Some((format!("{}{marker} ", " ".repeat(indent)), rest))
}

/// `**bold**` and `` `code` `` as styled pieces; a mark without its pair stays as typed.
fn inline(s: &str, st: St) -> Vec<Piece> {
    let mut out: Vec<Piece> = vec![];
    let mut plain = String::new();
    let mut rest = s;
    let flush = |plain: &mut String, out: &mut Vec<Piece>| {
        if !plain.is_empty() {
            out.push((std::mem::take(plain), st));
        }
    };
    while let Some(c) = rest.chars().next() {
        if let Some(r) = rest.strip_prefix('`')
            && let Some(end) = r.find('`').filter(|&e| e > 0)
        {
            flush(&mut plain, &mut out);
            out.push((r[..end].to_string(), st.fg(COOK)));
            rest = &r[end + 1..];
            continue;
        }
        if let Some(r) = rest.strip_prefix("**")
            && let Some(end) = r.find("**").filter(|&e| e > 0)
        {
            flush(&mut plain, &mut out);
            out.extend(inline(&r[..end], st.add_modifier(Modifier::BOLD)));
            rest = &r[end + 2..];
            continue;
        }
        plain.push(c);
        rest = &rest[c.len_utf8()..];
    }
    flush(&mut plain, &mut out);
    out
}

/// Pieces split at spaces into words; pieces with no space between them stay one word.
fn words(pieces: &[Piece]) -> Vec<Word> {
    let mut out: Vec<Word> = vec![];
    let mut cur: Word = vec![];
    for (text, st) in pieces {
        for c in text.chars() {
            if c.is_whitespace() {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
                continue;
            }
            match cur.last_mut() {
                Some((t, s)) if s == st => t.push(c),
                _ => cur.push((c.to_string(), *st)),
            }
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn word_width(w: &[Piece]) -> usize {
    w.iter().map(|(t, _)| t.width()).sum()
}

/// The first `room` columns of a word (at least one character) and the rest.
fn split(word: &[Piece], room: usize) -> (Word, Word) {
    let mut head: Word = vec![];
    let mut tail: Word = vec![];
    let mut used = 0;
    for (text, st) in word {
        let mut h = String::new();
        let mut t = String::new();
        for c in text.graphemes(true) {
            let cw = c.width();
            if tail.is_empty() && t.is_empty() && (used + cw <= room || used == 0) {
                h.push_str(c);
                used += cw;
            } else {
                t.push_str(c);
            }
        }
        if !h.is_empty() {
            head.push((h, *st));
        }
        if !t.is_empty() {
            tail.push((t, *st));
        }
    }
    (head, tail)
}

/// Words laid out in rows of `w` columns, after `lead` (a list marker in its style) on the
/// first row and as many spaces on the rest.
fn wrap(
    words: &[Word],
    w: usize,
    lead: Option<(String, ratatui::style::Color)>,
    base: St,
) -> Vec<Row> {
    let hang = lead.as_ref().map_or(0, |(l, _)| l.width());
    let room = w.saturating_sub(hang).max(1);
    let mut lines = vec![];
    let mut join = "\n";
    let mut cur: Word = vec![];
    let mut used = 0;
    for word in words {
        let ww = word_width(word);
        if used > 0 && used + 1 + ww <= room {
            cur.push((" ".into(), base));
            cur.extend(word.iter().cloned());
            used += 1 + ww;
            continue;
        }
        if used > 0 {
            lines.push((join, std::mem::take(&mut cur)));
            join = " ";
        }
        let mut word = word.clone();
        while word_width(&word) > room {
            let (head, tail) = split(&word, room);
            lines.push((join, head));
            join = "";
            word = tail;
        }
        used = word_width(&word);
        cur = word;
    }
    lines.push((join, cur));
    lines
        .into_iter()
        .enumerate()
        .map(|(i, (join, l))| {
            let mut row: Spans = match &lead {
                Some((text, c)) if i == 0 => vec![Span::styled(text.clone(), base.fg(*c))],
                Some(_) => vec![Span::styled(" ".repeat(hang), base)],
                None => vec![],
            };
            row.extend(l.into_iter().map(|(t, s)| Span::styled(t, s)));
            Row {
                spans: row,
                join,
                guides: usize::from(i > 0 && lead.is_some()),
            }
        })
        .collect()
}

/// `| a | b |` → `["a", "b"]`.
fn cells(line: &str) -> Vec<&str> {
    let t = line.trim();
    let t = t.strip_prefix('|').unwrap_or(t);
    let t = t.strip_suffix('|').unwrap_or(t);
    t.split('|').map(str::trim).collect()
}

/// `|---|:--:|`: the line under a table's header.
fn is_rule(cells: &[&str]) -> bool {
    cells.iter().all(|c| {
        let c = c.trim_matches(':');
        !c.is_empty() && c.chars().all(|ch| ch == '-')
    })
}

/// A markdown table drawn as Claude Code draws it (canvas `ThreadText`): a grid in guide
/// lines, a rule under every row, columns as wide as their text, the header centered. When
/// that is too wide the widest column gives way and its cells wrap; with no room for a column
/// each, the lines are cut as they are.
fn table(lines: &[&str], w: usize, base: St) -> Vec<Spans> {
    let body: Vec<Vec<&str>> = lines
        .iter()
        .map(|l| cells(l))
        .filter(|c| !is_rule(c))
        .collect();
    let n = body.iter().map(Vec::len).max().unwrap_or(0);
    let frame = 3 * n + 1;
    if n == 0 || w < frame + n {
        return lines
            .iter()
            .map(|l| {
                vec![Span::styled(
                    if l.width() <= w {
                        l.to_string()
                    } else {
                        theme::fit(l, w)
                    },
                    base,
                )]
            })
            .collect();
    }
    let grid: Vec<Vec<Vec<Word>>> = body
        .iter()
        .map(|r| {
            (0..n)
                .map(|c| words(&inline(r.get(c).copied().unwrap_or(""), base)))
                .collect()
        })
        .collect();
    let natural = |ws: &[Word]| -> usize {
        let total: usize = ws.iter().map(|x| word_width(x)).sum();
        (total + ws.len().saturating_sub(1)).max(1)
    };
    let mut widths: Vec<usize> = (0..n)
        .map(|c| grid.iter().map(|r| natural(&r[c])).max().unwrap_or(1))
        .collect();
    while widths.iter().sum::<usize>() > w - frame {
        let widest = (0..n)
            .max_by_key(|&c| (widths[c], std::cmp::Reverse(c)))
            .unwrap_or(0);
        widths[widest] -= 1;
    }
    let guide = St::default().fg(GUIDE);
    let rule = |l: &str, m: &str, r: &str| -> Spans {
        let mut s = l.to_string();
        for (c, cw) in widths.iter().enumerate() {
            s.push_str(&"─".repeat(cw + 2));
            s.push_str(if c + 1 == n { r } else { m });
        }
        vec![Span::styled(s, guide)]
    };
    let mut out = vec![rule("┌", "┬", "┐")];
    for (ri, r) in grid.iter().enumerate() {
        let wrapped: Vec<Vec<Row>> = (0..n).map(|c| wrap(&r[c], widths[c], None, base)).collect();
        let height = wrapped.iter().map(Vec::len).max().unwrap_or(1);
        for li in 0..height {
            let mut row: Spans = vec![Span::styled("│", guide)];
            for c in 0..n {
                let cell = wrapped[c]
                    .get(li)
                    .map(|r| r.spans.as_slice())
                    .unwrap_or_default();
                let used: usize = cell.iter().map(|s| s.content.width()).sum();
                let free = widths[c].saturating_sub(used);
                // The header is centered, the rest flush left.
                let left = if ri == 0 { free / 2 } else { 0 };
                row.push(Span::styled(" ".repeat(1 + left), base));
                row.extend_from_slice(cell);
                row.push(Span::styled(" ".repeat(free - left + 1), base));
                row.push(Span::styled("│", guide));
            }
            out.push(row);
        }
        out.push(if ri + 1 == grid.len() {
            rule("└", "┴", "┘")
        } else {
            rule("├", "┼", "┤")
        });
    }
    out
}

/// A line of a fenced block: behind `│ `, spaces kept, cut hard into rows.
fn code(line: &str, w: usize) -> Vec<Row> {
    let bar = || Span::styled("│ ", St::default().fg(GUIDE));
    let line = line.replace('\t', "    ");
    if line.is_empty() {
        return vec![Row {
            spans: vec![Span::styled("│", St::default().fg(GUIDE))],
            join: "\n",
            guides: 1,
        }];
    }
    let room = w.saturating_sub(2).max(1);
    let mut rows = vec![];
    let mut cur = String::new();
    let mut used = 0;
    for c in line.graphemes(true) {
        let cw = c.width();
        if used + cw > room && used > 0 {
            rows.push(std::mem::take(&mut cur));
            used = 0;
        }
        cur.push_str(c);
        used += cw;
    }
    rows.push(cur);
    rows.into_iter()
        .enumerate()
        .map(|(i, r)| Row {
            spans: vec![bar(), Span::styled(r, St::default().fg(COOK))],
            join: if i == 0 { "\n" } else { "" },
            guides: 1,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::theme;

    fn plain(rows: &[Row]) -> Vec<String> {
        rows.iter()
            .map(|r| {
                r.spans
                    .iter()
                    .map(|s| s.content.as_ref())
                    .collect::<String>()
            })
            .collect()
    }

    #[test]
    fn a_cached_render_is_the_render_and_is_kept() {
        let text = "**cached** text\n- an item";
        let base = St::default().fg(theme::TEXT);
        let first = render_cached(text, 40, base);
        assert_eq!(*first, render(text, 40, base));
        assert!(
            std::rc::Rc::ptr_eq(&first, &render_cached(text, 40, base)),
            "the second call is the cached rows"
        );
        assert_eq!(
            *render_cached(text, 20, base),
            render(text, 20, base),
            "another width, another render"
        );
    }

    fn base() -> St {
        St::default().fg(theme::TEXT)
    }

    /// The style of the span holding `needle`.
    fn style_of(rows: &[Row], needle: &str) -> St {
        rows.iter()
            .flat_map(|r| &r.spans)
            .find(|s| s.content.contains(needle))
            .map(|s| s.style)
            .expect(needle)
    }

    #[test]
    fn keeps_line_breaks_and_one_blank_between_paragraphs() {
        let rows = render("first line\nsecond line\n\n\n\nnew paragraph\n", 40, base());
        assert_eq!(
            plain(&rows),
            ["first line", "second line", "", "new paragraph"]
        );
    }

    #[test]
    fn bold_and_code_lose_their_marks_and_get_styles() {
        let rows = render("**2. Not me.** `kitchen spawn` said no.", 80, base());
        assert_eq!(plain(&rows), ["2. Not me. kitchen spawn said no."]);
        assert!(style_of(&rows, "Not").add_modifier.contains(Modifier::BOLD));
        assert_eq!(style_of(&rows, "spawn").fg, Some(theme::COOK));
        assert_eq!(style_of(&rows, "said").fg, Some(theme::TEXT));
    }

    #[test]
    fn punctuation_after_code_stays_on_its_word() {
        let rows = render("stopped via `kitchen stop`. Slots", 18, base());
        assert_eq!(plain(&rows), ["stopped via", "kitchen stop.", "Slots"]);
    }

    #[test]
    fn unclosed_marks_stay_as_they_are() {
        let rows = render("a ** b and `c", 40, base());
        assert_eq!(plain(&rows), ["a ** b and `c"]);
    }

    #[test]
    fn list_items_hang_their_wrapped_lines_under_their_text() {
        let rows = render(
            "- press A on the acme row\n12. twelfth item wraps",
            14,
            base(),
        );
        assert_eq!(
            plain(&rows),
            [
                "- press A on",
                "  the acme row",
                "12. twelfth",
                "    item wraps"
            ]
        );
        assert_eq!(
            style_of(&rows, "- ").fg,
            Some(theme::DIM),
            "the marker is dim"
        );
    }

    #[test]
    fn a_quote_sits_behind_a_bar_in_italics_without_its_marks() {
        let rows = render(
            "before\n> Dear Tetiana,\n>\n> 1. first question wraps here\n\nafter",
            20,
            base(),
        );
        assert_eq!(
            plain(&rows),
            [
                "before",
                "│ Dear Tetiana,",
                "│",
                "│ 1. first question",
                "│    wraps here",
                "",
                "after"
            ]
        );
        assert_eq!(style_of(&rows, "│").fg, Some(theme::GUIDE));
        assert!(
            style_of(&rows, "Tetiana")
                .add_modifier
                .contains(Modifier::ITALIC)
        );
        assert!(
            !style_of(&rows, "after")
                .add_modifier
                .contains(Modifier::ITALIC)
        );
    }

    #[test]
    fn headings_are_bold_cream_without_their_hashes() {
        let rows = render("## Root cause\ntext", 40, base());
        assert_eq!(plain(&rows), ["Root cause", "text"]);
        let st = style_of(&rows, "cause");
        assert_eq!(st.fg, Some(theme::SOUS));
        assert!(st.add_modifier.contains(Modifier::BOLD));
    }

    #[test]
    fn a_fenced_block_keeps_its_spaces_behind_a_bar_and_is_cut_hard() {
        let rows = render(
            "before\n```text\n- Job `x` ran\n\n  run id 0832, long line\n```\nafter",
            16,
            base(),
        );
        assert_eq!(
            plain(&rows),
            [
                "before",
                "│ - Job `x` ran",
                "│",
                "│   run id 0832,",
                "│  long line",
                "after"
            ]
        );
        assert_eq!(style_of(&rows, "run id").fg, Some(theme::COOK));
        assert_eq!(style_of(&rows, "│").fg, Some(theme::GUIDE));
    }

    /// A table is drawn as Claude Code draws it: a grid in guide lines, columns as wide as
    /// their text, the header centered, marks drawn as in the text.
    #[test]
    fn a_table_is_drawn_as_a_grid() {
        let rows = render(
            "before\n| # | Name |\n|---|---|\n| 1 | **alpha** |\n| 22 | `b` |\nafter",
            40,
            base(),
        );
        assert_eq!(
            plain(&rows),
            [
                "before",
                "┌────┬───────┐",
                "│ #  │ Name  │",
                "├────┼───────┤",
                "│ 1  │ alpha │",
                "├────┼───────┤",
                "│ 22 │ b     │",
                "└────┴───────┘",
                "after"
            ]
        );
        assert_eq!(style_of(&rows, "┌").fg, Some(theme::GUIDE));
        assert!(
            style_of(&rows, "alpha")
                .add_modifier
                .contains(Modifier::BOLD)
        );
        let code = rows
            .iter()
            .flat_map(|r| &r.spans)
            .find(|s| s.content == "b")
            .expect("the code cell");
        assert_eq!(code.style.fg, Some(theme::COOK));
    }

    /// Too wide for the room: the widest column gives way and its cells wrap inside it.
    #[test]
    fn a_table_too_wide_wraps_its_widest_column() {
        let rows = render(
            "| k | text |\n|---|---|\n| 1 | one two three four |",
            20,
            base(),
        );
        assert_eq!(
            plain(&rows),
            [
                "┌───┬──────────────┐",
                "│ k │     text     │",
                "├───┼──────────────┤",
                "│ 1 │ one two      │",
                "│   │ three four   │",
                "└───┴──────────────┘"
            ]
        );
    }

    /// No room for a column each: the lines are cut as they are.
    #[test]
    fn a_table_with_no_room_is_cut() {
        let rows = render("| a | b | c |\n|---|---|---|\n| 1 | 2 | 3 |", 8, base());
        assert_eq!(plain(&rows), ["| a | b…", "|---|--…", "| 1 | 2…"]);
    }

    #[test]
    fn a_word_wider_than_the_line_is_split() {
        let rows = render("abcdefghij", 4, base());
        assert_eq!(plain(&rows), ["abcd", "efgh", "ij"]);
    }

    #[test]
    fn rows_never_exceed_the_width() {
        let text = "**Сам назначить не могу.** `kitchen spawn` отказал: «task is not assigned».\n- нажать `A` на строке acme\n```\nBug: the inspector bus hires several cooks\n```\n| # | Проверка | Частота |\n|---|---|---|\n| 1 | **prod-procs** живы | каждые 15 мин |";
        for w in [6, 11, 23, 40] {
            for r in render(text, w, base()) {
                let width: usize = r
                    .spans
                    .iter()
                    .map(|s| unicode_width::UnicodeWidthStr::width(s.content.as_ref()))
                    .sum();
                assert!(width <= w, "{w}: {r:?}");
            }
        }
    }
}
