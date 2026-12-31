//! Drawing. Every function here reads the `App` and the `Model` and writes to the frame,
//! recording what a mouse click on each area means (`Hits`).

mod cards;
mod chrome;
mod help;
mod history;
mod input_box;
mod inspector;
mod notice;
mod orders;
mod pass;
mod settings;
mod table;
mod thread;

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout};
use ratatui::style::Style as St;
use ratatui::widgets::{Block, Paragraph};

use super::app::{App, Hits, Tab, Target, ThreadSize, View};
use super::model::Model;
use super::theme;

/// Width from which the brigade table shows the pass beside it.
pub const SIDE_PASS_MIN_WIDTH: u16 = 140;

pub fn draw(f: &mut Frame, app: &App, m: &Model) -> Hits {
    let mut hits = Hits::default();
    let area = f.area();
    f.render_widget(
        Block::default().style(St::default().bg(theme::BG).fg(theme::TEXT)),
        area,
    );
    let banner = chrome::banner(m);
    // An open box that is not the thread's sits above the status line (canvas `Thread`).
    let bottom_box = app
        .input
        .editor()
        .filter(|_| !input_box::in_thread(app))
        .map(input_box::BoxBody::Editing);
    let box_h = bottom_box
        .as_ref()
        .map_or(0, |b| input_box::height(b, area.width));
    let [head, ban, body, boxed, status, foot] = Layout::vertical([
        Constraint::Length(3),
        Constraint::Length(u16::from(banner.is_some())),
        Constraint::Min(1),
        Constraint::Length(box_h),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(area);
    if let Some(b) = bottom_box {
        input_box::draw(
            f,
            boxed,
            input_box::bottom_title(app, m),
            b,
            app.open_stash(),
        );
        hits.add(boxed, Target::OpenBox);
    }
    let bar = St::default().bg(theme::BAR_BG);
    f.render_widget(
        Paragraph::new(chrome::header(app, m, head, &mut hits)).style(bar),
        head,
    );
    if let Some(b) = banner {
        f.render_widget(Paragraph::new(b), ban);
    }
    match app.toggles.tab {
        Tab::Brigade => {
            // The selected agent's thread sits under the brigade (canvas `Thread`).
            let (top, bottom) = match app.toggles.thread {
                ThreadSize::Full => (None, body),
                ThreadSize::Hide => {
                    let [a, b] =
                        Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).areas(body);
                    (Some(a), b)
                }
                ThreadSize::Half => {
                    let [a, b] =
                        Layout::vertical([Constraint::Percentage(45), Constraint::Percentage(55)])
                            .areas(body);
                    (Some(a), b)
                }
            };
            if let Some(top) = top {
                match app.toggles.view {
                    View::Table => table::draw(f, top, app, m, &mut hits),
                    View::Cards => cards::draw(f, top, app, m, &mut hits),
                }
            }
            thread::draw(f, bottom, app, m, &mut hits);
        }
        Tab::Pass => pass::draw(f, body, app, m, &mut hits),
        Tab::Orders => orders::draw(f, body, app, m, &mut hits),
        Tab::History => history::draw(f, body, app, m, &mut hits),
        Tab::Inspector => inspector::draw(f, body, app, m, &mut hits),
    }
    light_hover(f, app, &hits);
    f.render_widget(
        Paragraph::new(chrome::status_line(app, status.width)),
        status,
    );
    f.render_widget(
        Paragraph::new(chrome::footer(app, m, foot, &mut hits)).style(bar),
        foot,
    );
    if let Some(s) = &app.settings {
        settings::draw(f, area, m, s, &mut hits);
    }
    if app.help {
        help::draw(f, area);
    }
    hits
}

/// Light the pass item, option or plan item under the mouse: what a click there picks. The
/// selected item, a filled button and a tenant's chip (dark text) keep their own background.
fn light_hover(f: &mut Frame, app: &App, hits: &Hits) {
    let Some((x, y)) = app
        .hover
        .filter(|_| !app.help && app.input == super::app::Input::None)
    else {
        return;
    };
    let Some((area, t)) = hits.hit(x, y) else {
        return;
    };
    if !matches!(
        t,
        Target::PassRow(_)
            | Target::PassOption { .. }
            | Target::PassKey(_)
            | Target::NoticeRow(_)
            | Target::NoticeOption { .. }
            | Target::OrderRow(_)
            | Target::OrderKey(_)
            | Target::Url(_)
            | Target::PlanItem { .. }
    ) {
        return;
    }
    let buf = f.buffer_mut();
    for p in area.intersection(buf.area).positions() {
        if let Some(cell) = buf.cell_mut(p)
            && cell.bg != theme::SELECTED_BG
            && cell.bg != theme::SOUS
            && cell.fg != theme::BG
        {
            cell.set_bg(theme::HOVER_BG);
        }
    }
}

#[cfg(test)]
mod shots;
#[cfg(test)]
pub(super) mod tests;
