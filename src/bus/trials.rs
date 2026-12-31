//! Puts the outcome of a profile's trial on the pass once its time is up, as a notice of the
//! chef's: nobody has to remember it (spec 2027-01-01-kitchen-cook-profiles).

use chrono::{DateTime, Utc};

use super::log;
use crate::commands::setup::ORCHA;
use crate::config::Config;
use crate::lang::Lang;
use crate::ledger::{Ledger, NewNotice};
use crate::profiles::report;

/// The longest a trial with too few cooks goes on.
const MAX_PERIODS: u32 = 4;

pub(super) fn run(ledger: &Ledger, cfg: &Config, now: DateTime<Utc>) -> anyhow::Result<()> {
    for t in ledger.trials()? {
        let due = DateTime::parse_from_rfc3339(&t.due_at).is_ok_and(|d| d <= now);
        if t.reported_at.is_some() || !due {
            continue;
        }
        // Gone from the config: nothing is asked for any more, and nobody waits for the report.
        let Some(period) = cfg
            .defaults
            .profiles
            .get(&t.profile)
            .and_then(|p| p.trial())
        else {
            continue;
        };
        // The notice is the chef's: without one it waits.
        let Some(chef) = ledger.chef()? else {
            continue;
        };
        let rows = ledger.trial_rows(&t.profile)?;
        if report::smaller(&rows) < report::ENOUGH && t.periods < MAX_PERIODS {
            ledger.extend_trial(&t.profile, now, period)?;
            log(format!(
                "trial of {}: too few cooks, one more period",
                t.profile
            ));
            continue;
        }
        let lang = cfg.defaults.language.unwrap_or_default();
        let notice = NewNotice {
            remind_after: cfg.notice_remind(ORCHA),
            tenant: ORCHA.into(),
            agent_id: chef.id,
            task_id: format!("trial-{}", t.profile),
            title: match lang {
                Lang::Ru => format!("Повара {} и full: что показало сравнение", t.profile),
                Lang::En => format!("Cooks {} and full: what the comparison shows", t.profile),
            },
            body: report::text(lang, &t.profile, &rows),
            options: vec![],
            links: vec![],
        };
        ledger.immediate(|l| {
            let id = l.add_notice(&notice)?;
            l.mark_trial_reported(&t.profile)?;
            l.log_event(
                "trial_reported",
                &serde_json::json!({"profile": t.profile, "notice": id}),
            )
        })?;
        log(format!("trial of {}: reported", t.profile));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::testkit::Kit;
    use crate::ledger::Role;
    use std::time::Duration;

    const WEEK: Duration = Duration::from_secs(7 * 86_400);

    fn kit(cooks: usize) -> Kit {
        let mut k = Kit::new();
        let p = crate::profiles::Profile {
            when: "code".into(),
            args: vec!["--lean".into()],
            rules: None,
            agent: "claude".into(),
            trial: Some("7d".into()),
        };
        k.cfg.defaults.profiles.insert("lean".into(), p);
        for i in 0..cooks {
            let c = k.agent(Role::Cook, &format!("p{i}"));
            k.ledger.take_turn(c, "t", "lean", WEEK).unwrap();
            k.ledger.create_task("t", "T-1", "x", c).unwrap();
            k.ledger.finish_task(c, "done", None, None, "—").unwrap();
        }
        k
    }

    fn after(k: &Kit, days: i64) -> usize {
        let now = Utc::now() + chrono::Duration::days(days);
        run(&k.ledger, &k.cfg, now).unwrap();
        k.ledger.notices(None, true).unwrap().len()
    }

    #[test]
    fn the_report_comes_once_when_the_week_is_up() {
        let k = kit(30);
        let chef = k.agent(Role::Chef, "pc");
        assert_eq!(after(&k, 6), 0);
        assert_eq!(after(&k, 8), 1);
        assert_eq!(after(&k, 9), 1, "once");
        let n = k.ledger.notices(None, true).unwrap().remove(0);
        assert_eq!((n.agent_id, n.tenant.as_str()), (chef, ORCHA));
        assert!(
            n.body.contains("| cooks finished | 15 | 15 |"),
            "{}",
            n.body
        );
    }

    #[test]
    fn it_waits_for_a_chef() {
        let k = kit(30);
        assert_eq!(after(&k, 8), 0);
        k.agent(Role::Chef, "pc");
        assert_eq!(after(&k, 8), 1);
    }

    #[test]
    fn too_few_cooks_extend_it_four_periods_at_most() {
        let k = kit(4);
        k.agent(Role::Chef, "pc");
        for (days, notices) in [(8, 0), (9, 0), (16, 0), (24, 0), (32, 1)] {
            assert_eq!(after(&k, days), notices, "day {days}");
        }
    }

    #[test]
    fn a_profile_gone_from_the_config_is_not_reported() {
        let mut k = kit(30);
        k.agent(Role::Chef, "pc");
        k.cfg.defaults.profiles.clear();
        assert_eq!(after(&k, 8), 0);
    }
}
