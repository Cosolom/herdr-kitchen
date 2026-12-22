//! Log lines of the bus, the inspector, the subtasks poller and the board.
//!
//! They print to the process's own output, except in the board: its terminal belongs to the
//! TUI, and a line printed over it stays on screen as debris (ratatui redraws only the cells
//! it changed). The board answers questions in its own process, which runs bus code that
//! logs, so it sends every line to a file instead.

use std::io::Write as _;
use std::path::PathBuf;
use std::sync::Mutex;

static FILE: Mutex<Option<PathBuf>> = Mutex::new(None);

#[derive(Clone, Copy)]
pub enum Out {
    Stdout,
    Stderr,
}

/// From now on, every line in this process goes to `path` (appended).
pub fn to_file(path: PathBuf) {
    *FILE.lock().unwrap_or_else(|e| e.into_inner()) = Some(path);
}

pub fn emit(out: Out, line: &str) {
    let file = FILE.lock().unwrap_or_else(|e| e.into_inner()).clone();
    match (file, out) {
        (Some(p), _) => {
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(p)
            {
                let _ = writeln!(f, "{line}");
            }
        }
        (None, Out::Stdout) => println!("{line}"),
        (None, Out::Stderr) => eprintln!("{line}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_diverted_line_goes_to_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("board.log");
        to_file(p.clone());
        emit(Out::Stdout, "pass: agent #63 moved on");
        emit(Out::Stderr, "board: ledger read failed");
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(text.contains("pass: agent #63 moved on\n"), "{text}");
        assert!(text.contains("board: ledger read failed\n"), "{text}");
    }
}
