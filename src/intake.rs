//! What `kitchen assign` was given in place of a task id (spec 2026-12-12-kitchen-intake).

/// The word the human typed where a task id goes.
#[derive(Debug, PartialEq, Eq)]
pub enum Word {
    /// A task id as is: `ACME-123`, `logs-cleanup`.
    Id(String),
    /// A bare tracker number: `123`, in the tenant's standard prefix.
    Number(String),
    /// A link, a phrase, anything else: the sous finds out what it is.
    Other,
}

/// The prefix of the ids kitchen gives intake tasks.
pub const PREFIX: &str = "intake-";

/// Reads `word`: an id has ASCII letters, digits, `_` `.` `-` and a `-` inside.
pub fn classify(word: &str) -> Word {
    if !word.is_empty() && word.chars().all(|c| c.is_ascii_digit()) {
        return Word::Number(word.to_string());
    }
    let chars_ok = word
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c));
    let inner_dash = word.contains('-') && !word.starts_with('-') && !word.ends_with('-');
    if !word.is_empty() && chars_ok && inner_dash {
        Word::Id(word.to_string())
    } else {
        Word::Other
    }
}

/// Whether `task` is an intake id kitchen gave (`intake-3`).
pub fn is_intake(task: &str) -> bool {
    task.strip_prefix(PREFIX)
        .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_ids_numbers_and_the_rest() {
        assert_eq!(classify("ACME-123"), Word::Id("ACME-123".into()));
        assert_eq!(classify("logs-cleanup"), Word::Id("logs-cleanup".into()));
        assert_eq!(
            classify("fix-sentry-sweep"),
            Word::Id("fix-sentry-sweep".into())
        );
        assert_eq!(classify("123"), Word::Number("123".into()));
        for other in [
            "https://x.slack.com/archives/C1/p1",
            "fix",
            "-a",
            "a-",
            "",
            "a b",
            "PNE_705",
        ] {
            assert_eq!(classify(other), Word::Other, "{other:?}");
        }
    }

    #[test]
    fn intake_ids() {
        assert!(is_intake("intake-3"));
        assert!(!is_intake("intake-"));
        assert!(!is_intake("intake-a"));
        assert!(!is_intake("ACME-3"));
    }
}
