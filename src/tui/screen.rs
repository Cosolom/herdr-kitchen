//! The board's frame goes to the terminal whole. Written straight to stdout a frame leaves in
//! 1 KB pieces, flushed in the middle for the cursor, and Herdr shows what it has so far: a
//! tab switch was seen painting in two or more steps. Here a frame is gathered in memory and
//! written once, between the marks of a synchronized update (DEC 2026), which Herdr and
//! Windows Terminal show at once; a terminal that does not know the marks ignores them.

use std::cell::RefCell;
use std::io::{self, Write};
use std::rc::Rc;

const BEGIN: &[u8] = b"\x1b[?2026h";
const END: &[u8] = b"\x1b[?2026l";

/// The writer ratatui draws into; its clones share one frame.
#[derive(Clone, Default)]
pub struct Screen(Rc<RefCell<Vec<u8>>>);

impl Screen {
    /// Writes the frame gathered since the last commit; nothing when there is none.
    pub fn commit(&self, out: &mut impl Write) -> io::Result<()> {
        let mut frame = self.0.borrow_mut();
        if frame.is_empty() {
            return Ok(());
        }
        let whole = [BEGIN, &frame, END].concat();
        frame.clear();
        out.write_all(&whole)?;
        out.flush()
    }
}

impl Write for Screen {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(b);
        Ok(b.len())
    }

    /// Ratatui flushes in the middle of a frame (the cursor): only `commit` writes it out.
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Records each write apart.
    #[derive(Default)]
    struct Out(Vec<Vec<u8>>);

    impl Write for Out {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            self.0.push(b.to_vec());
            Ok(b.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_frame_is_one_write_between_the_marks() {
        let screen = Screen::default();
        let mut pen = screen.clone();
        pen.write_all(b"first half").unwrap();
        pen.flush().unwrap();
        pen.write_all(b", second half").unwrap();
        let mut out = Out::default();
        screen.commit(&mut out).unwrap();
        let want = [BEGIN, b"first half, second half", END].concat();
        assert_eq!(out.0, [want], "one write, marked");
    }

    #[test]
    fn an_empty_frame_writes_nothing() {
        let mut out = Out::default();
        Screen::default().commit(&mut out).unwrap();
        assert!(out.0.is_empty());
    }
}
