//! Pauses above and below a job (ledger v8): all checks, a tenant, or one check. A job's own
//! pause stays `jobs.paused`. Each level is its own switch: resuming all resumes nothing
//! paused on its own.

use chrono::{DateTime, Utc};
use rusqlite::params;

use super::Ledger;

/// What is paused. `All` is stored as tenant `*`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Hold {
    All,
    Tenant(String),
    Check {
        tenant: String,
        job: String,
        check: String,
    },
}

impl Hold {
    fn key(&self) -> (&str, &str, &str) {
        match self {
            Hold::All => ("*", "", ""),
            Hold::Tenant(t) => (t, "", ""),
            Hold::Check { tenant, job, check } => (tenant, job, check),
        }
    }
}

/// Every hold with when it began.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Holds {
    rows: Vec<(Hold, DateTime<Utc>)>,
}

impl Holds {
    fn find(&self, h: &Hold) -> Option<DateTime<Utc>> {
        self.rows.iter().find(|(x, _)| x == h).map(|(_, at)| *at)
    }

    pub fn all(&self) -> Option<DateTime<Utc>> {
        self.find(&Hold::All)
    }

    /// The tenant's own hold (not "all").
    pub fn tenant(&self, tenant: &str) -> Option<DateTime<Utc>> {
        self.find(&Hold::Tenant(tenant.into()))
    }

    pub fn check(&self, tenant: &str, job: &str, check: &str) -> Option<DateTime<Utc>> {
        self.find(&Hold::Check {
            tenant: tenant.into(),
            job: job.into(),
            check: check.into(),
        })
    }

    /// Nothing of the tenant runs: all or the tenant is held.
    pub fn tenant_held(&self, tenant: &str) -> bool {
        self.all().is_some() || self.tenant(tenant).is_some()
    }

    /// The check's result climbs nothing: its tenant or the check itself is held.
    pub fn check_held(&self, tenant: &str, job: &str, check: &str) -> bool {
        self.tenant_held(tenant) || self.check(tenant, job, check).is_some()
    }
}

impl Ledger {
    /// Hold (`on`) or release; holding twice keeps the first time.
    pub fn set_hold(&self, h: &Hold, on: bool) -> anyhow::Result<()> {
        let (t, j, c) = h.key();
        if on {
            self.conn.execute(
                "INSERT OR IGNORE INTO holds(tenant, job, check_id, at) VALUES (?1, ?2, ?3, ?4)",
                params![t, j, c, super::now()],
            )?;
        } else {
            self.conn.execute(
                "DELETE FROM holds WHERE tenant = ?1 AND job = ?2 AND check_id = ?3",
                params![t, j, c],
            )?;
        }
        Ok(())
    }

    pub fn holds(&self) -> anyhow::Result<Holds> {
        let mut st = self
            .conn
            .prepare("SELECT tenant, job, check_id, at FROM holds ORDER BY at")?;
        let rows = st.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?;
        let mut out = Holds::default();
        for row in rows {
            let (t, j, c, at) = row?;
            let hold = match (t.as_str(), j.is_empty()) {
                ("*", _) => Hold::All,
                (_, true) => Hold::Tenant(t),
                _ => Hold::Check {
                    tenant: t,
                    job: j,
                    check: c,
                },
            };
            let at = DateTime::parse_from_rfc3339(&at)
                .map(|t| t.with_timezone(&Utc))
                .unwrap_or_default();
            out.rows.push((hold, at));
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(t: &str, j: &str, c: &str) -> Hold {
        Hold::Check {
            tenant: t.into(),
            job: j.into(),
            check: c.into(),
        }
    }

    #[test]
    fn holds_round_trip_and_cover_levels() {
        let l = Ledger::open_memory().unwrap();
        assert_eq!(l.holds().unwrap(), Holds::default());
        for h in [
            Hold::All,
            Hold::Tenant("nova".into()),
            check("nova", "server", "disk"),
        ] {
            l.set_hold(&h, true).unwrap();
            l.set_hold(&h, true).unwrap(); // idempotent
        }
        let h = l.holds().unwrap();
        assert_eq!(h.rows.len(), 3);
        assert!(h.check_held("nova", "server", "disk") && h.tenant_held("acme"));
        l.set_hold(&Hold::All, false).unwrap();
        let h = l.holds().unwrap();
        assert!(
            !h.tenant_held("acme") && h.check_held("nova", "x", "y"),
            "the tenant still holds nova"
        );
        assert!(!h.check_held("acme", "server", "disk"));
        l.set_hold(&Hold::Tenant("nova".into()), false).unwrap();
        let h = l.holds().unwrap();
        assert!(!h.check_held("nova", "x", "y"));
        assert!(
            h.check_held("nova", "server", "disk") && h.check("nova", "server", "disk").is_some()
        );
        assert!(h.all().is_none() && h.tenant("nova").is_none());
    }
}
