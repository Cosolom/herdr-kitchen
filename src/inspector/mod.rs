//! The inspector: scheduled jobs per tenant (script checks, checkups, agent routines).
//!
//! Spec: `docs/superpowers/specs/2026-11-23-kitchen-inspector-design.md`. Verdicts come only
//! from scripts; agent work is a cook in the tenant's brigade.

pub mod answer;
pub mod brief;
pub mod config;
pub mod envelope;
pub mod exec;
pub mod react;
pub mod runner;
pub mod sched;
pub mod schedule;
pub mod sous;
pub mod triage;
