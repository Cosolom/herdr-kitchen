//! Cook names: `<ref> <short>` (spec 2026-12-10-kitchen-names-and-steps §4). The tracker
//! number (kitchen's task id without one) comes first, then 2–4 words of what the cook does.

/// Most words a `short` may have; the skill asks for 2–4, kitchen refuses only more.
pub const SHORT_WORDS: usize = 4;
/// Longest `short`, in characters.
pub const SHORT_LEN: usize = 32;

/// Slug `s` into a lower-case kebab `short`; refuses an empty one, more than
/// [`SHORT_WORDS`] words or more than [`SHORT_LEN`] characters.
pub fn short(s: &str) -> anyhow::Result<String> {
    let slug = crate::commands::spawn::slug(s);
    let words: Vec<&str> = slug.split('-').filter(|w| !w.is_empty()).collect();
    let out = words.join("-");
    if words.is_empty() {
        anyhow::bail!(
            "--short {s:?} is empty after slugging: use 2-4 latin words, e.g. crowdsec-bans"
        );
    }
    if words.len() > SHORT_WORDS {
        anyhow::bail!("--short {out:?} has {} words: use 2-4", words.len());
    }
    if out.len() > SHORT_LEN {
        anyhow::bail!("--short {out:?} is longer than {SHORT_LEN} characters");
    }
    Ok(out)
}

/// A tracker number: `[A-Za-z0-9_.-]+`.
pub fn check_ref(r: &str) -> anyhow::Result<()> {
    if r.is_empty()
        || !r
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c))
    {
        anyhow::bail!(
            "invalid --ref {r:?}: use the tracker number as written (letters, digits, - _ .)"
        );
    }
    Ok(())
}

/// The cook's name from its lead (ref, else the task id) and its short.
pub fn compose(lead: &str, short: &str) -> String {
    format!("{lead} {short}")
}

/// Whether `query` names the cook `name`: the full name, or its lead alone.
pub fn matches(name: &str, query: &str) -> bool {
    name == query
        || name
            .strip_prefix(query)
            .is_some_and(|rest| rest.starts_with(' '))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_slugs_and_limits() {
        assert_eq!(short("CrowdSec bans").unwrap(), "crowdsec-bans");
        assert_eq!(short("a  b--c").unwrap(), "a-b-c");
        assert_eq!(short(" -x- ").unwrap(), "x");
        assert!(short("").is_err());
        assert!(short("Блокировки").is_err(), "nothing left after the slug");
        assert!(short("a b c d e").is_err(), "five words");
        assert!(short(&"w".repeat(40)).is_err(), "too long");
    }

    #[test]
    fn ref_charset() {
        assert!(check_ref("ACME-3609").is_ok());
        assert!(check_ref("fix_x.1").is_ok());
        assert!(check_ref("a b").is_err());
        assert!(check_ref("").is_err());
    }

    #[test]
    fn compose_joins_with_one_space() {
        assert_eq!(
            compose("ACME-3609", "crowdsec-bans"),
            "ACME-3609 crowdsec-bans"
        );
    }

    #[test]
    fn matches_full_name_or_ref() {
        assert!(matches("ACME-3609 crowdsec-bans", "ACME-3609"));
        assert!(matches(
            "ACME-3609 crowdsec-bans",
            "ACME-3609 crowdsec-bans"
        ));
        assert!(!matches("ACME-36091 x", "ACME-3609"));
        assert!(!matches("ACME-3609 crowdsec-bans", "crowdsec-bans"));
        // A cook named before v15 keeps its free-form name.
        assert!(matches("checkout", "checkout"));
    }
}
