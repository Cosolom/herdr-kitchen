//! Standing permissions: what agents do without asking (spec
//! 2026-12-31-kitchen-standing-permissions).
//!
//! `allow = [...]` in `[defaults]` or a `[[tenant]]`. Kitchen carries out `hire` itself
//! (`kitchen propose`); it does not sit between an agent and a server, so the others reach the
//! agents as words: a cook in its brief, a sous in `kitchen status`.

use serde::Deserialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Allow {
    /// The sous staffs a task it proposes.
    Hire,
    /// Read on the project's servers.
    ServerRead,
    /// Merge and deploy the task's own work.
    Ship,
    /// Change things on the project's servers.
    ServerWrite,
}

impl Allow {
    pub const ALL: [Allow; 4] = [
        Allow::Hire,
        Allow::ServerRead,
        Allow::Ship,
        Allow::ServerWrite,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Allow::Hire => "hire",
            Allow::ServerRead => "server-read",
            Allow::Ship => "ship",
            Allow::ServerWrite => "server-write",
        }
    }

    /// What a cook may do under it; `None` for what only the sous uses.
    fn for_cook(self) -> Option<&'static str> {
        match self {
            Allow::Hire => None,
            Allow::ServerRead => Some(
                "read on the project's servers as their normal user, never root: logs, status, \
                 files, `SELECT`. Not secrets the task does not need",
            ),
            Allow::Ship => Some(
                "merge this task's own PR and deploy it by the project's runbook, once the tests \
                 are green and the review is done; then check the result. Tests not green, no \
                 review, or somebody else's PR: ask",
            ),
            Allow::ServerWrite => Some(
                "change things on the project's servers as their normal user, never root, only \
                 what this task needs, after a copy of what you change",
            ),
        }
    }
}

/// The access rule of a cook's brief (lines under rule 1).
pub fn brief_rule(allow: &[Allow]) -> String {
    let may: Vec<String> = Allow::ALL
        .into_iter()
        .filter(|a| allow.contains(a))
        .filter_map(|a| Some(format!("     - `{}`: {}.\n", a.name(), a.for_cook()?)))
        .collect();
    let mut s = String::new();
    if !may.is_empty() {
        s.push_str(
            "   - **Allowed without asking.** The human gave a standing yes to the following; do \
             it and do not ask again:\n",
        );
        s.push_str(&may.concat());
        s.push_str(
            "     Always ask first: root, deleting data, money, access rights and secrets, a \
             planned outage, messages to people, and anything you are not sure falls under the \
             list.\n     \
             A project rule that says to ask first is answered by this yes. Project rules on how \
             the work is done (which model, which runbook) still hold, and so does a rule that \
             wants the human's word for each single run. In a scheduled run the line on \
             production access in the task below wins.\n     \
             Name in your final summary everything you merged, deployed or changed on a server.\n",
        );
    }
    s.push_str(
        "   - **Access is one question a task.** Need access or a go-ahead you do not have? Think \
         through the whole task and ask early for all of it in one question, not step by step.\n",
    );
    s
}

/// The tenant's line in `kitchen status`; `None` when nothing is allowed.
pub fn status_line(allow: &[Allow]) -> Option<String> {
    let names: Vec<&str> = Allow::ALL
        .into_iter()
        .filter(|a| allow.contains(a))
        .map(Allow::name)
        .collect();
    (!names.is_empty()).then(|| format!("allowed without asking: {}", names.join(", ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_brief_names_only_what_is_allowed() {
        let none = brief_rule(&[]);
        assert!(!none.contains("Allowed without asking"), "{none}");
        assert!(none.contains("one question a task"), "{none}");
        assert_eq!(
            brief_rule(&[Allow::Hire]),
            none,
            "hiring is the sous's, a cook does not read of it"
        );
        let read = brief_rule(&[Allow::ServerRead]);
        assert!(
            read.contains("`server-read`") && read.contains("Always ask first: root"),
            "{read}"
        );
        assert!(
            !read.contains("`ship`") && !read.contains("`server-write`"),
            "{read}"
        );
    }

    #[test]
    fn the_status_line_lists_the_names() {
        assert_eq!(status_line(&[]), None);
        assert_eq!(
            status_line(&[Allow::Ship, Allow::Hire]).unwrap(),
            "allowed without asking: hire, ship"
        );
    }
}
