//! Selection uses the same styled rows the thread paints. Only the body spans participate:
//! sender labels, timestamps, padding and repeated markdown guides never enter the clipboard.
use std::{ops::Range, rc::Rc};

use ratatui::{
    Frame,
    layout::Rect,
    style::{Modifier, Style},
    text::Line,
};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use super::app::{Hits, Target};

#[derive(Debug)]
pub(super) struct Row {
    pub line: Line<'static>,
    pub body: Range<usize>,
    pub join: &'static str,
}

/// View identity, independent of how many conversation rows currently fit or have arrived.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Viewport {
    pub agent: i64,
    pub area: Rect,
    pub frame: Rect,
    pub plain: bool,
}

#[derive(Debug)]
pub(super) struct Page {
    viewport: Viewport,
    area: Rect,
    rows: Vec<Row>,
}

impl Page {
    pub fn new(viewport: Viewport, height: u16) -> Self {
        Self {
            viewport,
            area: Rect {
                y: viewport.area.bottom() - height,
                height,
                ..viewport.area
            },
            rows: Vec::with_capacity(height.into()),
        }
    }

    pub fn push(&mut self, row: Row) {
        self.rows.push(row);
    }

    pub fn draw(&self, f: &mut Frame) {
        for (i, row) in self.rows.iter().enumerate() {
            f.render_widget(
                &row.line,
                Rect {
                    y: self.area.y + i as u16,
                    height: 1,
                    ..self.area
                },
            );
        }
    }

    // (row, column) has the reading order, including for a backwards drag.
    fn point(&self, x: u16, y: u16) -> (u16, u16) {
        if y < self.area.y {
            return (self.area.y, self.area.x);
        }
        if y >= self.area.bottom() {
            return (self.area.bottom() - 1, self.area.right() - 1);
        }
        (y, x.clamp(self.area.x, self.area.right() - 1))
    }
}

#[derive(Clone, Debug)]
pub(super) struct Drag {
    page: Rc<Page>,
    pub target: Option<Target>,
    anchor: (u16, u16),
    end: (u16, u16),
}

impl Drag {
    pub fn start(hits: &Hits, x: u16, y: u16) -> Option<Self> {
        let page = hits.thread.as_ref()?;
        page.area.contains((x, y).into()).then(|| Self {
            page: page.clone(),
            target: hits.at(x, y).cloned(),
            anchor: (y, x),
            end: (y, x),
        })
    }

    pub fn update(&mut self, x: u16, y: u16) {
        self.end = self.page.point(x, y);
    }

    pub fn moved(&self) -> bool {
        self.anchor != self.end
    }

    /// Walk selected graphemes once, identically for highlighting and copying. Cell endpoints
    /// are inclusive; touching either half of a wide glyph selects the entire glyph.
    fn visit(&self, mut emit: impl FnMut(&str, u16, Range<u16>)) {
        let (first, last) = (self.anchor.min(self.end), self.anchor.max(self.end));
        for y in first.0..=last.0 {
            let row = &self.page.rows[usize::from(y - self.page.area.y)];
            let left = if y == first.0 {
                first.1
            } else {
                self.page.area.x
            };
            let right = if y == last.0 {
                last.1 + 1
            } else {
                self.page.area.right()
            };
            let mut x = self.page.area.x as usize
                + row.line.spans[..row.body.start]
                    .iter()
                    .map(|s| s.width())
                    .sum::<usize>();
            'spans: for span in &row.line.spans[row.body.clone()] {
                for g in span.content.graphemes(true) {
                    let end = x + g.width();
                    if x >= usize::from(right) || end > usize::from(self.page.area.right()) {
                        break 'spans;
                    }
                    if end > usize::from(left) && x < end {
                        emit(g, y, x as u16..end as u16);
                    }
                    x = end;
                }
            }
        }
    }

    pub fn matches(&self, current: &Option<Rc<Page>>) -> bool {
        current.as_ref().is_some_and(|p| Rc::ptr_eq(p, &self.page))
    }

    pub fn copy(&self) -> Option<String> {
        let mut text = String::new();
        let mut previous = None;
        self.visit(|part, y, _| {
            let row = usize::from(y - self.page.area.y);
            // Join rows only between selected glyphs: a press or release in an empty
            // margin doesn't add a newline, but blank rows inside a selection do.
            if let Some(prev) = previous
                && prev < row
            {
                for r in &self.page.rows[prev + 1..=row] {
                    text.push_str(r.join);
                }
            }
            text.push_str(part);
            previous = Some(row);
        });
        (!text.is_empty()).then_some(text)
    }

    pub fn draw_frozen(&self, viewport: Viewport, f: &mut Frame) -> Option<Rc<Page>> {
        if viewport != self.page.viewport {
            return None;
        }
        self.page.draw(f);
        if self.moved() {
            let style = Style::default().add_modifier(Modifier::REVERSED);
            self.visit(|_, y, cells| {
                for x in cells {
                    f.buffer_mut()[(x, y)].set_style(style);
                }
            });
        }
        Some(self.page.clone())
    }
}
