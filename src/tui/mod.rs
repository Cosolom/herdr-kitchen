//! `kitchen tui`: the board. A standalone ledger client: a refresh thread reads the ledger
//! and the Herdr snapshot, a worker thread runs actions (CLI-verb functions), the UI thread
//! only draws and handles keys.

pub mod app;
pub mod burst;
pub mod drafts;
pub mod editor;
pub mod inspector;
pub mod markdown;
pub mod model;
pub mod orders;
pub mod presence;
pub mod runtime;
pub mod screen;
pub mod seen;
mod selection;
pub mod theme;
pub mod view;
