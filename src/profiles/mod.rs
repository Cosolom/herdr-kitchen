//! Cook profiles (spec 2027-01-01-kitchen-cook-profiles): named sets of arguments the sous picks
//! from at hire. `full`, the cook's command as it is, is built in and the default.

use std::collections::BTreeMap;

use serde::Deserialize;

pub mod report;

/// The built-in profile: nothing added to the cook's command.
pub const FULL: &str = "full";

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    /// Tells the sous which tasks it fits.
    pub when: String,
    /// Added after the cook's command.
    pub args: Vec<String>,
    /// Goes into the brief: what such a cook no longer reads elsewhere.
    #[serde(default)]
    pub rules: Option<String>,
    /// The agent the arguments are for.
    #[serde(default = "claude")]
    pub agent: String,
    /// Compare it with `full` for this long (`7d`): every other cook asked for starts as `full`.
    #[serde(default)]
    pub trial: Option<String>,
}

fn claude() -> String {
    "claude".into()
}

pub type Profiles = BTreeMap<String, Profile>;

/// Refuses what `load` must not take; `own`: a tenant's table.
pub(crate) fn check(profiles: &Profiles, own: bool) -> anyhow::Result<()> {
    for (name, p) in profiles {
        anyhow::ensure!(
            name != FULL,
            "profile \"{FULL}\" is built in (the cook's command as it is); pick another name"
        );
        anyhow::ensure!(
            !p.when.trim().is_empty(),
            "profile \"{name}\": `when` is empty"
        );
        anyhow::ensure!(!p.args.is_empty(), "profile \"{name}\" has no args");
        if let Some(t) = &p.trial {
            anyhow::ensure!(
                !own,
                "profile \"{name}\": `trial` goes into [defaults.profiles.{name}]"
            );
            period(t).map_err(|e| anyhow::anyhow!("profile \"{name}\": {e:#}"))?;
        }
    }
    Ok(())
}

/// `trial` as a duration: a day to a year.
fn period(s: &str) -> anyhow::Result<std::time::Duration> {
    let d =
        crate::inspector::config::parse_duration(s).map_err(|e| anyhow::anyhow!("trial: {e:#}"))?;
    anyhow::ensure!(
        (86_400..=365 * 86_400).contains(&d.as_secs()),
        "trial {s:?} must be 1d to 365d"
    );
    Ok(d)
}

impl Profile {
    /// How long one period of the trial takes, if there is one. `load` has checked the value.
    pub fn trial(&self) -> Option<std::time::Duration> {
        self.trial.as_deref().and_then(|t| period(t).ok())
    }
}

/// `status`'s line: what the sous picks from; `None` when only `full` is there.
pub fn status_line(profiles: &Profiles) -> Option<String> {
    (!profiles.is_empty()).then(|| {
        let own: Vec<_> = profiles
            .iter()
            .map(|(n, p)| format!("{n} ({})", p.when))
            .collect();
        format!("profiles: {FULL} (default), {}", own.join(", "))
    })
}
