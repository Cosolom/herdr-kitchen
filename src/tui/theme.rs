//! Colors and glyphs of the approved canvas (`docs/design/canvas/Legend.dc.html`).
//! Every state has its own glyph, so nothing relies on hue alone.

use ratatui::style::Color;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use super::model::{Disp, NodeRole};

const fn rgb(hex: u32) -> Color {
    Color::Rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

pub const CHEF: Color = rgb(0xb4a3f5);
pub const SOUS: Color = rgb(0xead9a2);
pub const COOK: Color = rgb(0x7fbbe3);
pub const COMMIS: Color = rgb(0x7fd1c2);
pub const INSPECTOR: Color = rgb(0xe3b566);
pub const RED: Color = rgb(0xf07272);
pub const BLUE: Color = rgb(0x7fbbe3);
pub const GREEN: Color = rgb(0xa7cf7f);
pub const AMBER: Color = rgb(0xe3b566);
pub const DIM: Color = rgb(0x9195ad);
/// Agent and run states in Herdr's colors (its sidebar's `status_color`): working yellow,
/// blocked red, done teal (our blue), idle green.
pub const WORKING: Color = AMBER;
pub const DONE: Color = BLUE;
pub const IDLE: Color = GREEN;
/// Queued, not yet at work (a scheduled task): the sous cream, apart from working yellow.
pub const QUEUED: Color = SOUS;
pub const TEXT: Color = rgb(0xdcd8c8);
pub const GUIDE: Color = rgb(0x5d6180);
pub const SELECTED_BG: Color = rgb(0x2f3247);
/// A question on a card and a waiting card in style C (canvas `Cards`).
pub const QUESTION_BG: Color = rgb(0x2b2030);
/// Under the mouse: what a click on the pass picks (canvas `Pass`, prop `hover`).
pub const HOVER_BG: Color = rgb(0x34374f);
/// The "all checks paused" line and a held button (canvas `Inspector`, prop `pause`).
pub const HOLD_BG: Color = rgb(0x33301f);
/// A held button's frame (canvas `Inspector`: a resume's border).
pub const HOLD_BORDER: Color = rgb(0x5a5032);
pub const PANEL_BG: Color = rgb(0x24263a);
/// An incoming turn in the thread (canvas `Thread`): your words, and any other sender's.
pub const IN_YOU_BG: Color = rgb(0x2c3050);
pub const IN_BG: Color = rgb(0x24263a);
pub const BORDER: Color = rgb(0x3a3d54);
/// Under a long paste's token in an input box (canvas `Thread`, `input = typing + paste`).
pub const PASTE_BG: Color = rgb(0x2c2e40);
/// Screen background (canvas body).
pub const BG: Color = rgb(0x1b1c26);
/// Header and footer bars.
pub const BAR_BG: Color = rgb(0x222433);
/// The pass beside the brigade table.
pub const SIDE_BG: Color = rgb(0x1f2030);

/// Default tenant badge colors, by tenant order (canvas `Legend`, tenant badge).
pub const PALETTE: [Color; 8] = [
    rgb(0xf2a65a),
    rgb(0x6fb3ff),
    rgb(0xf27ea9),
    rgb(0x9ad46a),
    rgb(0xc58af9),
    rgb(0x5bc0de),
    rgb(0xe3d26f),
    rgb(0xff8f70),
];

/// `#rrggbb` → a color.
pub fn parse_hex(s: &str) -> Option<Color> {
    let h = s.trim().strip_prefix('#')?;
    if h.len() != 6 {
        return None;
    }
    u32::from_str_radix(h, 16).ok().map(rgb)
}

/// A tenant chip: the badge in dark bold text on the tenant's color, then a space.
pub fn chip(b: Option<&super::model::Badge>) -> Vec<ratatui::text::Span<'static>> {
    use ratatui::style::{Modifier, Style};
    match b {
        Some(b) => vec![
            // Padded like the canvas chip, so the code reads as a tag, not as text.
            ratatui::text::Span::styled(
                format!(" {} ", b.text),
                Style::default()
                    .fg(BG)
                    .bg(b.color)
                    .add_modifier(Modifier::BOLD),
            ),
            ratatui::text::Span::raw(" "),
        ],
        None => vec![],
    }
}

pub fn role_color(r: NodeRole) -> Color {
    match r {
        NodeRole::Kitchen | NodeRole::Chef => CHEF,
        NodeRole::Tenant | NodeRole::Sous => SOUS,
        NodeRole::Cook => COOK,
        NodeRole::Commis => COMMIS,
        NodeRole::Inspector => INSPECTOR,
        NodeRole::Rest => DIM,
    }
}

/// `c` at 13 % over the screen's background: a tenant's header row (canvas `Main`).
pub fn tint(c: Color) -> Color {
    let (Color::Rgb(r, g, b), Color::Rgb(br, bg, bb)) = (c, BG) else {
        return BG;
    };
    let over = |c: u8, b: u8| ((u16::from(c) * 13 + u16::from(b) * 87) / 100) as u8;
    Color::Rgb(over(r, br), over(g, bg), over(b, bb))
}

pub fn role_tag(r: NodeRole) -> &'static str {
    match r {
        NodeRole::Kitchen => "kitchen",
        NodeRole::Chef => "chef",
        NodeRole::Tenant | NodeRole::Sous => "sous",
        NodeRole::Cook => "cook",
        NodeRole::Commis => "commis",
        NodeRole::Inspector => "inspector",
        NodeRole::Rest => "",
    }
}

/// Glyph and color of a display state.
pub fn glyph(d: Disp) -> (&'static str, Color) {
    match d {
        Disp::Working => ("●", WORKING),
        Disp::Waiting => ("●", RED),
        Disp::Unread => ("●", DONE),
        Disp::Idle => ("○", IDLE),
        Disp::Done => ("✓", DONE),
        Disp::Failed => ("✕", RED),
        Disp::Asleep => ("◌", DIM),
    }
}

/// Glyph, color and status word of a tenant's inspector row, by its worst check (canvas
/// `Main`, `Legend`): `✕ fail`, `▲ warn`, `▲ unknown`, `◆ ok`; `○` with no checks or no
/// results yet.
pub fn checks_state(c: Option<&super::model::Checks>) -> (&'static str, Color, &'static str) {
    match c.map(|c| c.counts) {
        Some([_, _, f, _]) if f > 0 => ("✕", RED, "fail"),
        Some([_, w, _, _]) if w > 0 => ("▲", AMBER, "warn"),
        Some([_, _, _, u]) if u > 0 => ("▲", AMBER, "unknown"),
        Some([p, _, _, _]) if p > 0 => ("◆", GREEN, "ok"),
        _ => ("○", DIM, ""),
    }
}

pub fn disp_text(d: Disp) -> &'static str {
    match d {
        Disp::Working => "working",
        Disp::Waiting => "waiting",
        Disp::Unread => "unread",
        Disp::Idle => "idle",
        Disp::Done => "done",
        Disp::Failed => "failed",
        Disp::Asleep => "asleep",
    }
}

/// Task status color (history).
pub fn status_color(s: &str) -> Color {
    match s {
        "in progress" => WORKING,
        "waiting" | "failed" => RED,
        "done" => DONE,
        "scheduled" => QUEUED,
        _ => DIM,
    }
}

pub fn money(v: Option<f64>) -> String {
    v.map_or("—".into(), |v| format!("${v:.2}"))
}

pub fn tokens(v: Option<i64>) -> String {
    match v {
        None => "—".into(),
        Some(t) if t >= 1_000_000 => format!("{:.1}M", t as f64 / 1e6),
        Some(t) if t >= 1_000 => format!("{}k", t / 1_000),
        Some(t) => t.to_string(),
    }
}

/// `own / tree`, or just `own` when they are equal (a leaf).
pub fn pair(own: &str, tree: &str) -> String {
    if own == tree {
        own.to_string()
    } else {
        format!("{own} / {tree}")
    }
}

/// The end of `s` that fits in `w` columns, led by `…` when the start is cut: an input line
/// keeps what you are typing (and the caret after it) in view.
pub fn tail(s: &str, w: usize) -> String {
    if s.width() <= w {
        return s.to_string();
    }
    if w == 0 {
        return String::new();
    }
    let mut kept = vec![];
    let mut used = 1;
    for c in s.chars().rev() {
        let cw = c.width().unwrap_or(0);
        if used + cw > w {
            break;
        }
        kept.push(c);
        used += cw;
    }
    std::iter::once('…').chain(kept.into_iter().rev()).collect()
}

/// Pad or cut `s` to exactly `w` terminal columns (cut text ends with `…`).
pub fn fit(s: &str, w: usize) -> String {
    let width = s.width();
    if width <= w {
        return format!("{s}{}", " ".repeat(w - width));
    }
    if w == 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut used = 0;
    for c in s.chars() {
        let cw = c.width().unwrap_or(0);
        if used + cw > w - 1 {
            break;
        }
        out.push(c);
        used += cw;
    }
    out.push('…');
    used += 1;
    out + &" ".repeat(w.saturating_sub(used))
}

/// Word-wrap `s` to lines of at most `w` columns; a word longer than `w` is split.
/// Always at least one line, so every source line keeps its row.
pub fn wrap(s: &str, w: usize) -> Vec<String> {
    let w = w.max(1);
    let mut out = vec![];
    let mut cur = String::new();
    for mut word in s.split_whitespace() {
        // A word wider than a whole line goes out in line-sized pieces.
        while word.width() > w {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            let mut used = 0;
            let mut cut = word.len();
            for (i, c) in word.char_indices() {
                let cw = c.width().unwrap_or(0);
                if used + cw > w {
                    cut = i;
                    break;
                }
                used += cw;
            }
            if cut == 0 {
                cut = word.chars().next().map_or(word.len(), char::len_utf8);
            }
            out.push(word[..cut].to_string());
            word = &word[cut..];
        }
        if word.is_empty() {
            continue;
        }
        if !cur.is_empty() && cur.width() + 1 + word.width() > w {
            out.push(std::mem::take(&mut cur));
        }
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(word);
    }
    if !cur.is_empty() || out.is_empty() {
        out.push(cur);
    }
    out
}

/// A bar of `w` cells for `ratio` (0..=1+), e.g. `▓▓▓░░`.
pub fn bar(ratio: f64, w: usize) -> String {
    let full = ((ratio.clamp(0.0, 1.0) * w as f64).round() as usize).min(w);
    format!("{}{}", "▓".repeat(full), "░".repeat(w - full))
}

/// The context window kitchen's agents run with, in thousands of tokens.
pub const CTX_WINDOW_K: i64 = 1000;
/// A context bar spans this share of the window: nearing the window itself is already bad.
const CTX_SCALE_PCT: i64 = 50;
/// Context color steps, in percent of the window: amber from 15 %, red from 25 %.
const CTX_AMBER_PCT: i64 = 15;
const CTX_RED_PCT: i64 = 25;

/// The full length of a context bar, in thousands of tokens: half the agent's window when its
/// transcript reports one (`window_k`), else half of `CTX_WINDOW_K` (500k).
pub fn ctx_scale_k(window_k: Option<i64>) -> i64 {
    window(window_k) * CTX_SCALE_PCT / 100
}

fn window(window_k: Option<i64>) -> i64 {
    window_k.filter(|w| *w > 0).unwrap_or(CTX_WINDOW_K)
}

/// How full a context bar is: `k` against half the window.
pub fn ctx_ratio(k: i64, window_k: Option<i64>) -> f64 {
    k as f64 / ctx_scale_k(window_k) as f64
}

/// A context's color: blue, amber from 15 % of the window, red from 25 %.
pub fn ctx_color(k: i64, window_k: Option<i64>) -> Color {
    let w = window(window_k);
    if k * 100 >= w * CTX_RED_PCT {
        RED
    } else if k * 100 >= w * CTX_AMBER_PCT {
        AMBER
    } else {
        BLUE
    }
}

/// Budget color: amber at 80 %, red at 100 %.
pub fn budget_color(ratio: f64) -> Color {
    if ratio >= 1.0 {
        RED
    } else if ratio >= 0.8 {
        AMBER
    } else {
        GREEN
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ctx_bar_without_a_window_is_unchanged() {
        // Today: a 1000k window, the bar over 500k, amber from 150k, red from 250k.
        assert_eq!(ctx_scale_k(None), 500);
        for k in [0, 100, 149, 150, 249, 250, 500, 1200] {
            let color = if k >= 250 {
                RED
            } else if k >= 150 {
                AMBER
            } else {
                BLUE
            };
            assert_eq!(ctx_color(k, None), color, "{k}");
            assert_eq!(ctx_ratio(k, None), k as f64 / 500.0, "{k}");
        }
    }

    #[test]
    fn ctx_bar_scales_to_the_window() {
        let w = Some(256);
        assert_eq!(ctx_scale_k(w), 128);
        assert_eq!(ctx_color(37, w), BLUE);
        assert_eq!(ctx_color(39, w), AMBER);
        assert_eq!(ctx_color(64, w), RED);
        assert_eq!(ctx_ratio(64, w), 0.5);
    }

    #[test]
    fn fit_pads_and_cuts_by_display_width() {
        assert_eq!(fit("ab", 4), "ab  ");
        assert_eq!(fit("abcdef", 4), "abc…");
        assert_eq!(fit("Привет мир", 6), "Приве…");
    }

    #[test]
    fn wrap_by_words_and_cuts_long_words() {
        assert_eq!(wrap("aa bb cc", 5), vec!["aa bb", "cc"]);
        assert_eq!(wrap("abcdefgh x", 3), vec!["abc", "def", "gh", "x"]);
        assert_eq!(wrap("", 5), vec![""]);
        assert_eq!(wrap("Привет мир", 6), vec!["Привет", "мир"]);
    }

    #[test]
    fn numbers() {
        assert_eq!(tokens(Some(31_200_000)), "31.2M");
        assert_eq!(tokens(Some(120_400)), "120k");
        assert_eq!(money(None), "—");
        assert_eq!(pair("$1.00", "$1.00"), "$1.00");
        assert_eq!(bar(0.6, 5), "▓▓▓░░");
        assert_eq!(budget_color(0.85), AMBER);
    }

    #[test]
    fn state_colors_follow_herdr() {
        // Herdr's sidebar: working yellow, blocked red, done teal (blue), idle green.
        assert_eq!(glyph(Disp::Working), ("●", AMBER));
        assert_eq!(glyph(Disp::Waiting), ("●", RED));
        assert_eq!(glyph(Disp::Done), ("✓", BLUE));
        assert_eq!(glyph(Disp::Idle), ("○", GREEN));
        assert_eq!(
            glyph(Disp::Unread),
            ("●", BLUE),
            "a finished turn not yet looked at, as Herdr draws it"
        );
        assert_eq!(status_color("in progress"), WORKING);
        assert_eq!(status_color("done"), DONE);
        assert_ne!(status_color("scheduled"), WORKING);
    }
}
