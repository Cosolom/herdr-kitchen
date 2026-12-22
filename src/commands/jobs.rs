//! `kitchen jobs`: list, run, pause, resume, ack and validate scheduled jobs (inspector).

use std::fmt::Write as _;

use super::{Ctx, exit};
use crate::inspector::envelope::Verdict;
use crate::inspector::sched::CHEF;
use crate::ledger::Role;

fn local(t: Option<chrono::DateTime<chrono::Utc>>) -> String {
    t.map_or("—".into(), |t| {
        t.with_timezone(&chrono::Local)
            .format("%m-%d %H:%M")
            .to_string()
    })
}

/// One line per job, then its checks that are not green. A tenant's agent sees only its
/// own tenant; the human and the chef see every tenant and the chef's jobs.
pub fn list(ctx: &Ctx, tenant: Option<&str>) -> anyhow::Result<String> {
    let own = ctx
        .caller()?
        .filter(|a| a.role != Role::Chef)
        .map(|a| a.tenant.unwrap_or_default());
    if let (Some(own), Some(t)) = (&own, tenant)
        && own != t
    {
        anyhow::bail!("tenant {t} is not yours; you see {own}");
    }
    let filter = tenant.map(str::to_string).or(own);
    let mut out = String::new();
    for f in ctx
        .ledger
        .job_files()?
        .into_iter()
        .filter(|f| filter.as_ref().is_none_or(|t| *t == f.tenant))
    {
        if let Some(e) = f.error {
            writeln!(out, "{}: {}: {e}", f.tenant, f.path)?;
        }
    }
    let holds = ctx.ledger.holds()?;
    if let Some(at) = holds.all() {
        writeln!(out, "paused: all since {}", local(Some(at)))?;
    }
    for t in ctx.cfg.tenants.iter().map(|t| t.id.as_str()).chain([CHEF]) {
        if let Some(at) = holds
            .tenant(t)
            .filter(|_| filter.as_ref().is_none_or(|f| f == t))
        {
            writeln!(out, "paused: {t} since {}", local(Some(at)))?;
        }
    }
    let states = ctx.ledger.check_states(filter.as_deref())?;
    for j in ctx.ledger.jobs(filter.as_deref())? {
        let mine: Vec<_> = states
            .iter()
            .filter(|s| s.tenant == j.tenant && s.job == j.id)
            .collect();
        let streak = mine.iter().map(|s| s.streak).max().unwrap_or(0);
        let verdict = j.last_verdict.map_or("—".to_string(), |v| {
            format!("{} {}", v.glyph(), v.as_str())
        });
        let request = match (j.run_requested, j.verify_requested) {
            (true, true) => " verify-requested",
            (true, false) => " run-requested",
            _ => "",
        };
        let flags = format!("{}{request}", if j.paused { " paused" } else { "" });
        writeln!(
            out,
            "{}  {}  {}  {}  last {}  next {}  {verdict}  streak {streak}{flags}",
            j.tenant,
            j.id,
            j.kind,
            j.schedule,
            local(j.last_run_at),
            local(j.next_due)
        )?;
        for s in mine
            .iter()
            .filter(|s| s.verdict != Verdict::Pass && s.verdict != Verdict::NA)
        {
            let acked = if s.acked_at.is_some() { " (acked)" } else { "" };
            let held = if holds.check(&s.tenant, &s.job, &s.check).is_some() {
                " (paused)"
            } else {
                ""
            };
            writeln!(
                out,
                "    {} {} ×{}{acked}{held}",
                s.check,
                s.verdict.as_str(),
                s.streak
            )?;
        }
    }
    if out.is_empty() {
        out.push_str("no jobs\n");
    }
    Ok(out)
}

/// `<tenant>/<job>`.
fn split2(target: &str) -> anyhow::Result<(&str, &str)> {
    target
        .split_once('/')
        .filter(|(t, j)| !t.is_empty() && !j.is_empty())
        .ok_or_else(|| exit(1, format!("{target:?}: expected <tenant>/<job>")))
}

/// Why a requested run of `t/j` would not start: the job, its tenant or all checks paused
/// (the scheduler drops such a request). `None` when it may run.
fn refusal(ctx: &Ctx, t: &str, j: &str) -> anyhow::Result<Option<String>> {
    let holds = ctx.ledger.holds()?;
    Ok(if holds.all().is_some() {
        Some("all checks are paused: resume them first".into())
    } else if holds.tenant(t).is_some() {
        Some(format!("{t} is paused: resume it first"))
    } else if ctx
        .ledger
        .jobs(Some(t))?
        .iter()
        .any(|r| r.id == j && r.paused)
    {
        Some(format!("{t}/{j} is paused: resume it first"))
    } else {
        None
    })
}

/// When a requested run starts: on the bus's next tick, or after the run at work.
fn starts(ctx: &Ctx, t: &str, j: &str) -> anyhow::Result<String> {
    Ok(match ctx.ledger.busy_run(t, j)? {
        Some(id) => format!("starts after run #{id} ends"),
        None => format!("starts within {}s", crate::bus::TICK.as_secs()),
    })
}

/// Ask the bus to run a job on its next tick (human or chef). A paused job refuses.
pub fn run(ctx: &Ctx, target: &str) -> anyhow::Result<String> {
    ctx.require_human_or_chef()?;
    let (t, j) = split2(target)?;
    if !ctx.ledger.jobs(Some(t))?.iter().any(|r| r.id == j) {
        return Err(exit(1, format!("no job {t}/{j}")));
    }
    if let Some(why) = refusal(ctx, t, j)? {
        return Err(exit(1, why));
    }
    ctx.ledger.request_run(t, j)?;
    crate::bus::wake(&ctx.state_dir);
    Ok(format!("run requested: {t}/{j} · {}", starts(ctx, t, j)?))
}

/// Ask the bus to run a job now to check a fix (a verification run, shown as `verify`). The
/// tenant's sous names a job of its own tenant (`<job>`); the human and the chef name
/// `<tenant>/<job>`. Never a schedule change, a pause or an ack; cooks may not.
pub fn verify(ctx: &Ctx, target: &str) -> anyhow::Result<String> {
    let (t, j) = match ctx.caller()? {
        Some(a) if a.role == Role::Sous => {
            let own = a.tenant.unwrap_or_default();
            if target.contains('/') {
                return Err(exit(
                    1,
                    format!("{target:?}: name a job of {own} (`kitchen jobs verify <job>`)"),
                ));
            }
            (own, target.to_string())
        }
        Some(a) if a.role != Role::Chef => {
            anyhow::bail!(
                "only the tenant's sous, the chef or the human request a verification run"
            )
        }
        _ => {
            let (t, j) = split2(target)?;
            (t.to_string(), j.to_string())
        }
    };
    if !ctx.ledger.jobs(Some(&t))?.iter().any(|r| r.id == j) {
        return Err(exit(1, format!("no job {t}/{j}")));
    }
    if let Some(why) = refusal(ctx, &t, &j)? {
        return Err(exit(1, why));
    }
    ctx.ledger.request_verify(&t, &j)?;
    ctx.ledger.log_event(
        "verify_requested",
        &serde_json::json!({"tenant": t, "job": j, "by": ctx.sender()?}),
    )?;
    crate::bus::wake(&ctx.state_dir);
    Ok(format!(
        "verification run requested: {t}/{j} · {}",
        starts(ctx, &t, &j)?
    ))
}

/// Triage a WARN: `ok` (this run counts as PASS) or `fail` (the ladder starts), with a
/// reason. The sous names `<job>/<check>` of its tenant, a cook a check of its own job, the
/// human and the chef `<tenant>/<job>/<check>`. The bus applies it on its next tick.
pub fn triage(ctx: &Ctx, target: &str, decision: &str, why: &str) -> anyhow::Result<String> {
    let ok = match decision {
        "ok" => true,
        "fail" => false,
        _ => return Err(exit(1, format!("{decision:?}: say ok or fail"))),
    };
    let why = why.trim();
    if why.is_empty() {
        return Err(exit(1, "--why: say why, the board shows it"));
    }
    let parts: Vec<&str> = target.split('/').collect();
    let (tenant, job, check, by) = match ctx.caller()? {
        None
        | Some(crate::ledger::Agent {
            role: Role::Chef, ..
        }) => {
            let [t, j, c] = parts[..] else {
                return Err(exit(
                    1,
                    format!("{target:?}: expected <tenant>/<job>/<check>"),
                ));
            };
            (t.to_string(), j.to_string(), c.to_string(), ctx.sender()?)
        }
        Some(a) => {
            let own = a.tenant.clone().unwrap_or_default();
            let [j, c] = parts[..] else {
                return Err(exit(
                    1,
                    format!("{target:?}: expected <job>/<check> of {own}"),
                ));
            };
            let by = match a.role {
                Role::Sous => "sous".to_string(),
                Role::Cook if a.job.as_deref() == Some(j) => format!("cook {}", a.name),
                Role::Cook => {
                    anyhow::bail!("a cook triages only its own job's checks ({j} is not yours)")
                }
                _ => anyhow::bail!(
                    "only the sous, the job's cook, the chef or the human triage a WARN"
                ),
            };
            (own, j.to_string(), c.to_string(), by)
        }
    };
    crate::inspector::triage::decide(ctx.ledger, &tenant, &job, &check, ok, &by, why)
}

/// Pause or resume (human or chef): `*` all checks, `<tenant>`, `<tenant>/<job>` (the job's
/// script does not run) or `<tenant>/<job>/<check>` (its result climbs nothing). Each level
/// is its own switch.
pub fn pause(ctx: &Ctx, target: &str, paused: bool) -> anyhow::Result<String> {
    use crate::ledger::Hold;
    ctx.require_human_or_chef()?;
    let what = if paused { "pause" } else { "resume" };
    let bad = || {
        exit(
            1,
            format!(
                "{target:?}: expected --all, <tenant>, <tenant>/<job> or <tenant>/<job>/<check>"
            ),
        )
    };
    let parts: Vec<&str> = target.split('/').collect();
    if parts.iter().any(|p| p.is_empty()) || parts.len() > 3 {
        return Err(bad());
    }
    let known_job = |t: &str, j: &str| -> anyhow::Result<bool> {
        Ok(ctx.ledger.jobs(Some(t))?.iter().any(|x| x.id == j))
    };
    let (hold, name) = match parts.as_slice() {
        ["*"] => (Hold::All, "all checks".to_string()),
        [t] => {
            if *t != CHEF && ctx.cfg.tenant(t).is_err() {
                return Err(exit(1, format!("no tenant {t}")));
            }
            (Hold::Tenant(t.to_string()), t.to_string())
        }
        [t, j] => {
            if !ctx.ledger.set_paused(t, j, paused)? {
                return Err(exit(1, format!("no job {t}/{j}")));
            }
            ctx.ledger
                .log_event(what, &serde_json::json!({"tenant": t, "job": j}))?;
            return Ok(format!("{t}/{j} {what}d"));
        }
        [t, j, c] => {
            if !known_job(t, j)? {
                return Err(exit(1, format!("no job {t}/{j}")));
            }
            (
                Hold::Check {
                    tenant: t.to_string(),
                    job: j.to_string(),
                    check: c.to_string(),
                },
                target.to_string(),
            )
        }
        _ => return Err(bad()),
    };
    ctx.ledger.set_hold(&hold, paused)?;
    ctx.ledger
        .log_event(what, &serde_json::json!({"scope": target}))?;
    Ok(format!("{name} {what}d"))
}

/// Stop paging a check: `<tenant>/<job>/<check>`, or `<tenant>/<check>` when one job has it.
pub fn ack(ctx: &Ctx, target: &str) -> anyhow::Result<String> {
    ctx.require_human_or_chef()?;
    let parts: Vec<&str> = target.splitn(3, '/').collect();
    let (t, j, c) = match parts.as_slice() {
        [t, j, c] => (t.to_string(), j.to_string(), c.to_string()),
        [t, c] => {
            let found = ctx.ledger.find_checks(t, c)?;
            match found.as_slice() {
                [(j, c)] => (t.to_string(), j.clone(), c.clone()),
                [] => return Err(exit(1, format!("no check {c} in {t}"))),
                many => {
                    let names: Vec<String> =
                        many.iter().map(|(j, c)| format!("{t}/{j}/{c}")).collect();
                    return Err(exit(
                        1,
                        format!("{c} is in several jobs; name one: {}", names.join(", ")),
                    ));
                }
            }
        }
        _ => {
            return Err(exit(
                1,
                format!("{target:?}: expected <tenant>/<job>/<check> or <tenant>/<check>"),
            ));
        }
    };
    // As the pass's ack option: the open escalation and sous report questions of the check and
    // of the checks sharing its escalation (acked with it) are answered `ack`. Taken before the
    // ack, so a question the bus opens meanwhile is not answered by it.
    let qids: Vec<i64> = match ctx.ledger.check_state(&t, &j, &c)? {
        Some(me) => ctx
            .ledger
            .check_states(Some(&t))?
            .into_iter()
            .filter(|s| {
                s.job == j
                    && (s.check == c
                        || (me.question_id.is_some() && s.question_id == me.question_id))
            })
            .flat_map(|s| [s.question_id, s.report_qid])
            .flatten()
            .collect(),
        None => Vec::new(),
    };
    if !ctx.ledger.ack_check(&t, &j, &c)? {
        return Err(exit(1, format!("no check {t}/{j}/{c}")));
    }
    ctx.ledger.log_event(
        "ack",
        &serde_json::json!({"tenant": t, "job": j, "check": c}),
    )?;
    for id in qids {
        if ctx.ledger.question(id)?.is_some_and(|q| q.status.is_open()) {
            ctx.ledger.mark_answered(id, "ack")?;
        }
    }
    Ok(format!("acked {t}/{j}/{c}: no more pages; still watched"))
}

/// Hand a job's failing checks (`<tenant>/<job>`), or one (`<tenant>/<job>/<check>`), to the
/// tenant's sous now, as the ladder's `sous` step does: marked handed, the `fix-<job>`
/// assignment, a prompt (human or chef; the inspector's `→ sous`). Refused when nothing there
/// fails, it is acked, already with the sous, or the tenant has no sous.
pub fn hand(ctx: &Ctx, target: &str) -> anyhow::Result<String> {
    ctx.require_human_or_chef()?;
    let by = if ctx.caller()?.is_some_and(|a| a.role == Role::Chef) {
        "chef"
    } else {
        "you"
    };
    let parts: Vec<&str> = target.splitn(3, '/').collect();
    let (t, j, c) = match parts.as_slice() {
        [t, j] if !t.is_empty() && !j.is_empty() => (*t, *j, None),
        [t, j, c] if !t.is_empty() && !j.is_empty() && !c.is_empty() => (*t, *j, Some(*c)),
        _ => {
            return Err(exit(
                1,
                format!("{target:?}: expected <tenant>/<job> or <tenant>/<job>/<check>"),
            ));
        }
    };
    if !ctx.ledger.jobs(Some(t))?.iter().any(|r| r.id == j) {
        return Err(exit(1, format!("no job {t}/{j}")));
    }
    let states: Vec<_> = ctx
        .ledger
        .check_states(Some(t))?
        .into_iter()
        .filter(|s| s.job == j && c.is_none_or(|c| s.check == c))
        .collect();
    if let Some(c) = c {
        match states.first() {
            None => return Err(exit(1, format!("no check {t}/{j}/{c}"))),
            Some(s) if s.streak == 0 => return Err(exit(1, format!("{t}/{j}/{c} is not failing"))),
            Some(s) if s.acked_at.is_some() => {
                return Err(exit(1, format!("{t}/{j}/{c} is acked")));
            }
            _ => {}
        }
    }
    let bad: Vec<_> = states
        .into_iter()
        .filter(|s| s.streak > 0 && s.acked_at.is_none())
        .collect();
    if bad.is_empty() {
        return Err(exit(
            1,
            format!("{t}/{j} has no failing check that is not acked"),
        ));
    }
    if bad.iter().all(|s| s.handed_at.is_some()) {
        return Err(exit(
            1,
            format!(
                "{t}/{j}{} is already with the sous",
                c.map(|c| format!("/{c}")).unwrap_or_default()
            ),
        ));
    }
    if ctx.ledger.sous_of(t)?.is_none() {
        return Err(exit(1, format!("{t} has no sous: start one first")));
    }
    let Some(run) = ctx.ledger.runs(t, j, 1)?.into_iter().next() else {
        return Err(exit(1, format!("{t}/{j} has no run yet")));
    };
    let handed = crate::inspector::sous::hand_by(ctx, t, j, &run, &bad, by)?;
    Ok(format!(
        "{t}/{j} → sous: {} · assigned {}",
        handed.join(", "),
        crate::inspector::sous::fix_task(j)
    ))
}

/// The sous brings its finding on a check back: `<job>/<check>`, or `<job>` when the job has
/// one check, in the calling sous's own tenant. Records the note (and the fix after
/// `\nFix: `). While the check is still bad and not acked, puts a question on the pass with
/// the author's options (kitchen carries them out, see `inspector::answer`); an open
/// escalation or an earlier report question of the check is closed as `reported`.
pub fn report(ctx: &Ctx, target: &str, note: &str, fix: Option<&str>) -> anyhow::Result<String> {
    let sous = match ctx.caller()? {
        Some(a) if a.role == Role::Sous => a,
        _ => anyhow::bail!("only the tenant's sous reports on a check (run it from the sous pane)"),
    };
    let tenant = sous
        .tenant
        .clone()
        .ok_or_else(|| anyhow::anyhow!("the sous has no tenant"))?;
    let s = match target.split_once('/') {
        Some((j, c)) => ctx
            .ledger
            .check_state(&tenant, j, c)?
            .ok_or_else(|| exit(1, format!("no check {tenant}/{j}/{c}")))?,
        None => {
            let mut found: Vec<_> = ctx
                .ledger
                .check_states(Some(&tenant))?
                .into_iter()
                .filter(|s| s.job == target)
                .collect();
            match found.len() {
                1 => found.remove(0),
                0 => return Err(exit(1, format!("no checks of job {tenant}/{target}"))),
                _ => {
                    // The job alone: one finding on all its bad checks, one question.
                    let bad: Vec<_> = found
                        .iter()
                        .filter(|s| s.streak > 0 && s.acked_at.is_none())
                        .cloned()
                        .collect();
                    if bad.is_empty() {
                        let names: Vec<String> = found
                            .iter()
                            .map(|s| format!("{}/{}", s.job, s.check))
                            .collect();
                        return Err(exit(
                            1,
                            format!(
                                "{target} has several checks and none is bad; name one: {}",
                                names.join(", ")
                            ),
                        ));
                    }
                    let mut out = String::new();
                    for s in bad {
                        out = report_state(ctx, &sous, s, note, fix)?;
                    }
                    return Ok(out);
                }
            }
        }
    };
    report_state(ctx, &sous, s, note, fix)
}

/// The pass text of report question `qid`: its checks (one finding may cover several of a
/// job) and the note they share.
fn report_question_text(ctx: &Ctx, qid: i64) -> anyhow::Result<Option<String>> {
    let states = ctx.ledger.report_states(qid)?;
    let Some(first) = states.first() else {
        return Ok(None);
    };
    let full = first.note.clone().unwrap_or_default();
    let (note, fix) = match full.split_once("\nFix: ") {
        Some((n, f)) => (n, Some(f)),
        None => (full.as_str(), None),
    };
    let checks: Vec<&str> = states.iter().map(|s| s.check.as_str()).collect();
    Ok(Some(ctx.cfg.lang(&first.tenant).report_text(
        &first.tenant,
        &first.job,
        &checks,
        note,
        fix,
    )))
}

/// The sous's report on check `s` of its tenant (`report`, a declined fix).
pub fn report_state(
    ctx: &Ctx,
    sous: &crate::ledger::Agent,
    mut s: crate::ledger::CheckState,
    note: &str,
    fix: Option<&str>,
) -> anyhow::Result<String> {
    let tenant = s.tenant.clone();
    let (job, check) = (s.job.clone(), s.check.clone());
    let note = note.trim();
    let full = match fix.map(str::trim).filter(|f| !f.is_empty()) {
        Some(f) => format!("{note}\nFix: {f}"),
        None => note.to_string(),
    };
    s.note = Some(full.clone());
    s.noted_at = Some(chrono::Utc::now());
    ctx.ledger.log_event(
        "check_report",
        &serde_json::json!({"tenant": tenant, "job": job, "check": check, "note": full}),
    )?;
    let quiet = if s.streak == 0 {
        Some("green")
    } else if s.acked_at.is_some() {
        Some("acked")
    } else {
        None
    };
    if let Some(why) = quiet {
        ctx.ledger.put_check_state(&s)?;
        return Ok(format!(
            "{job}/{check}: noted; the check is {why}, nothing goes to the pass"
        ));
    }
    let siblings: Vec<_> = ctx
        .ledger
        .check_states(Some(&tenant))?
        .into_iter()
        .filter(|o| o.job == job && o.check != check)
        .collect();
    let open = |q: i64| -> anyhow::Result<bool> {
        Ok(ctx.ledger.question(q)?.is_some_and(|q| q.status.is_open()))
    };
    // A report question other checks of the job stand on stays for them.
    let mut left = None;
    for q in [s.question_id, s.report_qid].into_iter().flatten() {
        if !open(q)? {
            continue;
        }
        if Some(q) == s.report_qid && siblings.iter().any(|o| o.report_qid == Some(q)) {
            left = Some(q);
        } else {
            ctx.ledger.close_question(q, "reported")?;
        }
    }
    // The same finding on another check of the job joins that check's open report question
    // (found live: one note on four checks put four alike questions on the pass).
    let mut joined = None;
    for o in &siblings {
        if let Some(q) = o.report_qid
            && o.note.as_deref() == Some(full.as_str())
            && open(q)?
        {
            joined = Some(q);
            break;
        }
    }
    let qid = match joined {
        Some(q) => {
            s.report_qid = Some(q);
            ctx.ledger.put_check_state(&s)?;
            if let Some(text) = report_question_text(ctx, q)? {
                ctx.ledger.set_question_text(q, &text)?;
            }
            q
        }
        None => {
            // Its own key: a new escalation of the check must not get this question back.
            let key = format!("{tenant}/{job}/{check} report");
            let lang = ctx.cfg.lang(&tenant);
            let fix = full.split_once("\nFix: ").map(|(_, f)| f);
            let text = lang.report_text(&tenant, &job, &[check.as_str()], note, fix);
            let options = crate::inspector::answer::report_options(lang, fix.is_some());
            let q = ctx
                .ledger
                .open_check_question(&tenant, sous.id, &key, &text, &options)?;
            s.report_qid = Some(q);
            ctx.ledger.put_check_state(&s)?;
            q
        }
    };
    if let Some(q) = left.filter(|q| *q != qid)
        && let Some(text) = report_question_text(ctx, q)?
    {
        ctx.ledger.set_question_text(q, &text)?;
    }
    Ok(format!("reported {job}/{check}: pass #{qid}"))
}

/// Deliver a chef job's run to the chef, signed `kitchen` (waking or starting it). Run by
/// the bus as a child process (`kitchen jobs deliver --run <id>`), so a slow wake never
/// blocks the bus. Only a pending chef delivery is accepted, once.
pub fn deliver(ctx: &Ctx, run_id: i64) -> anyhow::Result<String> {
    use crate::ledger::{Phase, Purpose};
    let run = ctx
        .ledger
        .run(run_id)?
        .ok_or_else(|| anyhow::anyhow!("no run #{run_id}"))?;
    if run.tenant != CHEF || run.purpose != Purpose::Deliver {
        anyhow::bail!("run #{run_id} is not a chef job delivery");
    }
    if run.phase != Phase::Script || run.agent_id.is_some() {
        anyhow::bail!("run #{run_id} was already delivered or ended");
    }
    let path = ctx.cfg.home.join("kitchen.toml");
    let jobs = crate::inspector::config::parse_home_jobs(&std::fs::read_to_string(&path)?)?;
    let job = jobs
        .iter()
        .find(|j| j.id == run.job)
        .ok_or_else(|| anyhow::anyhow!("no chef job {} in {}", run.job, path.display()))?;
    let text = crate::inspector::brief::job_brief(job, run_id, None, false);
    let out = super::setup::chef_say_as(ctx, &text, "kitchen")?;
    if let Some(chef) = ctx.ledger.chef()? {
        ctx.ledger.set_run_agent(run_id, chef.id)?;
    }
    ctx.ledger.log_event(
        "delivered",
        &serde_json::json!({"run": run_id, "job": run.job}),
    )?;
    Ok(out)
}

/// Parse a tenant's job file (or the chef's jobs in `kitchen.toml`) and print each job with
/// its next five runs; a parse error exits 1.
pub fn validate(ctx: &Ctx, tenant: &str) -> anyhow::Result<String> {
    use crate::inspector::config;
    let (path, home) = if tenant == CHEF {
        (ctx.cfg.home.join("kitchen.toml"), true)
    } else {
        (config::jobs_path(ctx.cfg.tenant(tenant)?), false)
    };
    let text =
        std::fs::read_to_string(&path).map_err(|e| exit(1, format!("{}: {e}", path.display())))?;
    let parsed = if home {
        config::parse_home_jobs(&text)
    } else {
        config::parse_jobs(&text)
    };
    let jobs = parsed.map_err(|e| exit(1, format!("{}: {e:#}", path.display())))?;
    let mut out = format!("{}: {} job(s)\n", path.display(), jobs.len());
    for j in &jobs {
        writeln!(
            out,
            "{}  {}  {}{}",
            j.id,
            j.kind().as_str(),
            j.schedule,
            if j.enabled { "" } else { "  (disabled)" }
        )?;
        let mut t = chrono::Local::now();
        for _ in 0..5 {
            t = j.schedule.next_after(t);
            writeln!(out, "    {}", t.format("%Y-%m-%d %H:%M %a"))?;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::testkit::{Kit, exit_code};
    use crate::inspector::envelope::Verdict;
    use crate::ledger::{CheckState, Phase, Purpose, Role};

    fn jobs(k: &Kit) {
        k.ledger
            .sync_jobs(
                "t",
                &[
                    ("server", "check", "every 15m"),
                    ("daily-wrap", "routine", "0 19 * * 1-5"),
                ],
            )
            .unwrap();
        k.ledger
            .sync_jobs("u", &[("backup", "check", "0 3 * * *")])
            .unwrap();
        k.ledger
            .sync_jobs("chef", &[("drift", "routine", "0 9 * * 1")])
            .unwrap();
        k.ledger
            .put_check_state(&CheckState {
                streak: 2,
                verdict: Verdict::Fail,
                ..CheckState::new("t", "server", "disk")
            })
            .unwrap();
        k.ledger
            .put_check_state(&CheckState::new("t", "server", "cpu"))
            .unwrap();
        k.ledger
            .put_check_state(&CheckState {
                streak: 1,
                verdict: Verdict::Unknown,
                ..CheckState::new("u", "backup", "age")
            })
            .unwrap();
    }

    #[test]
    fn list_shows_jobs_and_failing_checks() {
        let k = Kit::new();
        jobs(&k);
        let out = list(&k.ctx(None), None).unwrap();
        assert!(out.contains("t  server  check  every 15m"), "{out}");
        assert!(out.contains("    disk FAIL ×2"), "{out}");
        assert!(!out.contains("cpu"), "green checks stay quiet: {out}");
        assert!(
            out.contains("u  backup") && out.contains("chef  drift"),
            "{out}"
        );
        let only_t = list(&k.ctx(None), Some("t")).unwrap();
        assert!(!only_t.contains("backup"), "{only_t}");
    }

    #[test]
    fn list_shows_a_file_error() {
        let k = Kit::new();
        k.ledger
            .set_job_file("t", "/r/.kitchen/checks.toml", Some("line 1: expected `]`"))
            .unwrap();
        let out = list(&k.ctx(None), None).unwrap();
        assert!(
            out.contains("t: /r/.kitchen/checks.toml: line 1: expected `]`"),
            "{out}"
        );
    }

    #[test]
    fn list_from_a_tenant_agent_shows_only_its_tenant() {
        let k = Kit::new();
        jobs(&k);
        k.agent(Role::Cook, "p1");
        let out = list(&k.ctx(Some("p1")), None).unwrap();
        assert!(
            out.contains("server") && !out.contains("backup") && !out.contains("drift"),
            "{out}"
        );
        assert!(list(&k.ctx(Some("p1")), Some("u")).is_err());
    }

    #[test]
    fn run_sets_a_request_the_scheduler_takes() {
        let k = Kit::new();
        jobs(&k);
        run(&k.ctx(None), "t/server").unwrap();
        assert!(
            k.ledger
                .jobs(Some("t"))
                .unwrap()
                .iter()
                .find(|j| j.id == "server")
                .unwrap()
                .run_requested
        );
        assert_eq!(
            exit_code(&run(&k.ctx(None), "t/nope").unwrap_err()),
            Some(1)
        );
        assert_eq!(
            exit_code(&run(&k.ctx(None), "server").unwrap_err()),
            Some(1),
            "needs tenant/job"
        );
    }

    #[test]
    fn run_and_verify_wake_the_bus() {
        let k = Kit::new();
        jobs(&k);
        let ctx = k.ctx(None);
        std::fs::create_dir_all(&ctx.state_dir).unwrap();
        let wake = crate::bus::wake_path(&ctx.state_dir);
        assert!(!wake.exists());
        run(&ctx, "t/server").unwrap();
        assert!(wake.exists(), "run now");
        std::fs::remove_file(&wake).unwrap();
        verify(&ctx, "t/server").unwrap();
        assert!(wake.exists(), "verify");
    }

    #[test]
    fn run_says_when_it_starts() {
        let k = Kit::new();
        jobs(&k);
        let out = run(&k.ctx(None), "t/server").unwrap();
        assert_eq!(out, "run requested: t/server · starts within 10s");
        let rid = k
            .ledger
            .begin_run("t", "server", Purpose::Script, Phase::Script, None, true)
            .unwrap();
        let out = run(&k.ctx(None), "t/server").unwrap();
        assert_eq!(
            out,
            format!("run requested: t/server · starts after run #{rid} ends")
        );
    }

    #[test]
    fn run_on_a_paused_job_is_refused_not_dropped() {
        use crate::ledger::Hold;
        let k = Kit::new();
        jobs(&k);
        let requested = |k: &Kit| {
            k.ledger
                .jobs(Some("t"))
                .unwrap()
                .iter()
                .any(|j| j.id == "server" && j.run_requested)
        };
        k.ledger.set_paused("t", "server", true).unwrap();
        let e = run(&k.ctx(None), "t/server").unwrap_err();
        assert_eq!(exit_code(&e), Some(1));
        assert_eq!(e.to_string(), "t/server is paused: resume it first");
        k.ledger.set_paused("t", "server", false).unwrap();
        k.ledger.set_hold(&Hold::Tenant("t".into()), true).unwrap();
        assert_eq!(
            run(&k.ctx(None), "t/server").unwrap_err().to_string(),
            "t is paused: resume it first"
        );
        k.ledger.set_hold(&Hold::All, true).unwrap();
        assert_eq!(
            run(&k.ctx(None), "t/server").unwrap_err().to_string(),
            "all checks are paused: resume them first"
        );
        assert!(!requested(&k), "a refused request leaves no flag");
        assert_eq!(
            exit_code(&verify(&k.ctx(None), "t/server").unwrap_err()),
            Some(1),
            "a verify run too"
        );
    }

    /// `t/server/disk` WARN, waiting for its triage.
    fn warn(k: &Kit) {
        let t = crate::ledger::Triage {
            run: 1,
            since: chrono::Utc::now(),
            to: "sous".into(),
            qid: None,
            decision: None,
            keys: None,
        };
        k.ledger
            .put_check_state(&CheckState {
                verdict: Verdict::Warn,
                triage: Some(t),
                ..CheckState::new("t", "server", "disk")
            })
            .unwrap();
    }

    fn decision(k: &Kit) -> Option<crate::ledger::TriageDecision> {
        k.ledger
            .check_state("t", "server", "disk")
            .unwrap()
            .unwrap()
            .triage
            .unwrap()
            .decision
    }

    #[test]
    fn triage_by_the_sous_names_job_and_check() {
        let k = Kit::new();
        reporting(&k);
        warn(&k);
        let out = triage(&k.ctx(Some("ps")), "server/disk", "ok", "stage noise").unwrap();
        assert!(out.contains("t/server/disk: ok"), "{out}");
        let d = decision(&k).unwrap();
        assert_eq!(
            (d.ok, d.by.as_str(), d.why.as_str()),
            (true, "sous", "stage noise")
        );
        warn(&k);
        assert!(
            triage(&k.ctx(Some("ps")), "u/backup/age", "ok", "x").is_err(),
            "not its tenant"
        );
        assert!(
            triage(&k.ctx(Some("ps")), "server/disk", "maybe", "x").is_err(),
            "ok or fail"
        );
        assert!(
            triage(&k.ctx(Some("ps")), "server/disk", "fail", "  ").is_err(),
            "a reason"
        );
    }

    #[test]
    fn triage_by_a_cook_only_for_its_own_job_and_by_the_human_for_any() {
        let k = Kit::new();
        jobs(&k);
        warn(&k);
        let cook = k.agent(Role::Cook, "pc");
        k.ledger.set_agent_job(cook, "daily-wrap").unwrap();
        assert!(
            triage(&k.ctx(Some("pc")), "server/disk", "fail", "x").is_err(),
            "not its job"
        );
        k.ledger.set_agent_job(cook, "server").unwrap();
        triage(&k.ctx(Some("pc")), "server/disk", "fail", "disk fills").unwrap();
        assert!(
            decision(&k).unwrap().by.starts_with("cook "),
            "{:?}",
            decision(&k)
        );
        warn(&k);
        assert!(
            triage(&k.ctx(None), "server/disk", "ok", "x").is_err(),
            "the human names the tenant"
        );
        triage(&k.ctx(None), "t/server/disk", "ok", "fine").unwrap();
        assert_eq!(decision(&k).unwrap().by, "you");
    }

    #[test]
    fn verify_from_the_sous_requests_a_verify_run_of_its_own_job() {
        let k = Kit::new();
        reporting(&k);
        let out = verify(&k.ctx(Some("ps")), "server").unwrap();
        assert!(out.contains("t/server"), "{out}");
        let j = k
            .ledger
            .jobs(Some("t"))
            .unwrap()
            .into_iter()
            .find(|j| j.id == "server")
            .unwrap();
        assert!(j.run_requested && j.verify_requested, "{j:?}");
        let rid = k
            .ledger
            .begin_run("t", "server", Purpose::Script, Phase::Script, None, true)
            .unwrap();
        assert!(
            k.ledger.run(rid).unwrap().unwrap().verify,
            "the run the request starts is a verify run"
        );
        let j = k
            .ledger
            .jobs(Some("t"))
            .unwrap()
            .into_iter()
            .find(|j| j.id == "server")
            .unwrap();
        assert!(!j.run_requested && !j.verify_requested);
        assert_eq!(
            exit_code(&verify(&k.ctx(Some("ps")), "backup").unwrap_err()),
            Some(1),
            "not its tenant's job"
        );
        assert_eq!(
            exit_code(&verify(&k.ctx(Some("ps")), "u/backup").unwrap_err()),
            Some(1),
            "no other tenant"
        );
    }

    #[test]
    fn verify_is_not_for_cooks_and_takes_tenant_job_from_the_human() {
        let k = Kit::new();
        reporting(&k);
        k.agent(Role::Cook, "p1");
        assert!(verify(&k.ctx(Some("p1")), "server").is_err());
        verify(&k.ctx(None), "t/server").unwrap();
        assert!(
            k.ledger
                .jobs(Some("t"))
                .unwrap()
                .iter()
                .any(|j| j.id == "server" && j.verify_requested)
        );
        assert_eq!(
            exit_code(&verify(&k.ctx(None), "server").unwrap_err()),
            Some(1),
            "the human names the tenant"
        );
    }

    #[test]
    fn plain_run_request_is_not_a_verify_run() {
        let k = Kit::new();
        jobs(&k);
        run(&k.ctx(None), "t/server").unwrap();
        let rid = k
            .ledger
            .begin_run("t", "server", Purpose::Script, Phase::Script, None, true)
            .unwrap();
        assert!(!k.ledger.run(rid).unwrap().unwrap().verify);
    }

    #[test]
    fn pause_and_resume_flip_the_flag() {
        let k = Kit::new();
        jobs(&k);
        let paused = |k: &Kit| {
            k.ledger
                .jobs(Some("t"))
                .unwrap()
                .iter()
                .find(|j| j.id == "server")
                .unwrap()
                .paused
        };
        pause(&k.ctx(None), "t/server", true).unwrap();
        assert!(paused(&k));
        pause(&k.ctx(None), "t/server", false).unwrap();
        assert!(!paused(&k));
        assert_eq!(
            exit_code(&pause(&k.ctx(None), "t/nope", true).unwrap_err()),
            Some(1)
        );
    }

    #[test]
    fn ack_short_form_needs_one_job() {
        let k = Kit::new();
        jobs(&k);
        ack(&k.ctx(None), "t/disk").unwrap();
        assert!(
            k.ledger
                .check_state("t", "server", "disk")
                .unwrap()
                .unwrap()
                .acked_at
                .is_some()
        );
        k.ledger
            .put_check_state(&CheckState::new("t", "daily-wrap", "disk"))
            .unwrap();
        let e = ack(&k.ctx(None), "t/disk").unwrap_err();
        assert_eq!(exit_code(&e), Some(1));
        assert!(
            e.to_string().contains("t/server/disk") && e.to_string().contains("t/daily-wrap/disk"),
            "{e}"
        );
        ack(&k.ctx(None), "t/daily-wrap/disk").unwrap();
    }

    /// `t/server` with a run on disk, `disk` failing twice, a second failing check `mem`.
    fn handing(k: &Kit) {
        jobs(k);
        k.ledger
            .begin_run("t", "server", Purpose::Script, Phase::Script, None, false)
            .unwrap();
        k.ledger
            .put_check_state(&CheckState {
                streak: 1,
                verdict: Verdict::Fail,
                ..CheckState::new("t", "server", "mem")
            })
            .unwrap();
    }

    #[test]
    fn hand_gives_a_jobs_failing_checks_to_the_sous() {
        let k = Kit::new();
        handing(&k);
        k.agent(Role::Sous, "ps");
        let out = hand(&k.ctx(None), "t/server").unwrap();
        assert_eq!(out, "t/server → sous: disk, mem · assigned fix-server");
        for c in ["disk", "mem"] {
            let s = k.ledger.check_state("t", "server", c).unwrap().unwrap();
            assert!(s.handed_at.is_some() && s.told_at.is_some(), "{c}");
        }
        assert!(
            k.ledger
                .check_state("t", "server", "cpu")
                .unwrap()
                .unwrap()
                .handed_at
                .is_none(),
            "a green check stays"
        );
        assert!(
            k.ledger.has_assignment("t", "fix-server", "human").unwrap(),
            "command mode needs the assignment"
        );
        let prompt = k
            .api
            .calls()
            .into_iter()
            .find(|c| c.contains("fix-server"))
            .expect("the sous is prompted");
        assert!(prompt.contains("the author hands it to you"), "{prompt}");
        let ev = k.ledger.events_of_kind("reaction").unwrap();
        assert!(ev.iter().any(|e| e.contains("\"by\":\"you\"")), "{ev:?}");
    }

    #[test]
    fn hand_one_check_and_from_the_chef() {
        let k = Kit::new();
        handing(&k);
        k.agent(Role::Sous, "ps");
        k.agent(Role::Chef, "pc");
        let out = hand(&k.ctx(Some("pc")), "t/server/mem").unwrap();
        assert_eq!(out, "t/server → sous: mem · assigned fix-server");
        assert!(
            k.ledger
                .check_state("t", "server", "disk")
                .unwrap()
                .unwrap()
                .handed_at
                .is_none()
        );
        assert!(
            k.api
                .calls()
                .iter()
                .any(|c| c.contains("the chef hands it to you"))
        );
    }

    #[test]
    fn hand_refuses_what_it_cannot_hand() {
        let k = Kit::new();
        handing(&k);
        let e = hand(&k.ctx(None), "t/server").unwrap_err();
        assert_eq!(
            (exit_code(&e), e.to_string()),
            (Some(1), "t has no sous: start one first".to_string())
        );
        k.agent(Role::Sous, "ps");
        assert_eq!(
            hand(&k.ctx(None), "t/server/cpu").unwrap_err().to_string(),
            "t/server/cpu is not failing"
        );
        assert_eq!(
            exit_code(&hand(&k.ctx(None), "t/server/nope").unwrap_err()),
            Some(1)
        );
        assert_eq!(
            exit_code(&hand(&k.ctx(None), "t/nope").unwrap_err()),
            Some(1)
        );
        assert_eq!(
            exit_code(&hand(&k.ctx(None), "server").unwrap_err()),
            Some(1)
        );
        ack(&k.ctx(None), "t/server/mem").unwrap();
        assert_eq!(
            hand(&k.ctx(None), "t/server/mem").unwrap_err().to_string(),
            "t/server/mem is acked"
        );
        hand(&k.ctx(None), "t/server").unwrap();
        assert_eq!(
            hand(&k.ctx(None), "t/server").unwrap_err().to_string(),
            "t/server is already with the sous"
        );
        k.agent(Role::Cook, "p1");
        assert!(
            hand(&k.ctx(Some("p1")), "t/server").is_err(),
            "not for cooks"
        );
    }

    /// A sous of tenant `t` on pane `ps`, and `t/server/disk` failing twice.
    fn reporting(k: &Kit) -> i64 {
        jobs(k);
        k.agent(Role::Sous, "ps")
    }

    fn state(k: &Kit) -> CheckState {
        k.ledger
            .check_state("t", "server", "disk")
            .unwrap()
            .unwrap()
    }

    #[test]
    fn report_from_the_human_is_refused() {
        let k = Kit::new();
        reporting(&k);
        let e = report(&k.ctx(None), "server/disk", "x", None).unwrap_err();
        assert!(e.to_string().contains("only the tenant's sous"), "{e}");
        k.agent(Role::Cook, "p1");
        assert!(
            report(&k.ctx(Some("p1")), "server/disk", "x", None).is_err(),
            "a cook may not report"
        );
    }

    #[test]
    fn report_from_another_tenants_sous_is_refused() {
        let k = Kit::new();
        reporting(&k);
        k.api.add_pane("pu", "w2", crate::herdr::AgentStatus::Idle);
        k.ledger
            .register_agent(crate::ledger::NewAgent {
                tenant: Some("u".into()),
                role: Some(Role::Sous),
                pane_id: "pu".into(),
                name: "sous-u".into(),
                ..Default::default()
            })
            .unwrap();
        // `u` has no job `server`: the target is always the caller's own tenant.
        assert_eq!(
            exit_code(&report(&k.ctx(Some("pu")), "server/disk", "x", None).unwrap_err()),
            Some(1)
        );
        assert_eq!(state(&k).note, None, "t's check is untouched");
    }

    #[test]
    fn report_on_a_bad_check_opens_a_question() {
        let k = Kit::new();
        let sous = reporting(&k);
        let out = report(&k.ctx(Some("ps")), "server/disk", "false alarm", None).unwrap();
        let s = state(&k);
        assert_eq!(s.note.as_deref(), Some("false alarm"));
        assert!(s.noted_at.is_some());
        let qid = s.report_qid.expect("a report question");
        assert!(out.contains(&format!("pass #{qid}")), "{out}");
        let q = k.ledger.question(qid).unwrap().unwrap();
        assert_eq!(
            (q.kind, q.owner.as_str(), q.agent_id),
            (crate::ledger::QKind::Check, "human", sous)
        );
        assert_eq!(q.text, "sous t on server/disk: false alarm");
        assert_eq!(
            q.options,
            vec![
                "Ack: stop paging, keep watching".to_string(),
                "Run the check now: a PASS closes this".to_string()
            ]
        );
        assert_eq!(q.type_option, Some(3));
        assert!(q.status.is_open());
        assert!(k.ledger.events_of_kind("check_report").unwrap().len() == 1);
    }

    #[test]
    fn report_with_fix_offers_three_options() {
        let k = Kit::new();
        reporting(&k);
        report(
            &k.ctx(Some("ps")),
            "server/disk",
            "lock left over",
            Some("clear the lock"),
        )
        .unwrap();
        let s = state(&k);
        assert_eq!(
            s.note.as_deref(),
            Some("lock left over\nFix: clear the lock")
        );
        let q = k.ledger.question(s.report_qid.unwrap()).unwrap().unwrap();
        assert_eq!(
            q.text,
            "sous t on server/disk: lock left over\nFix: clear the lock"
        );
        assert_eq!(
            q.options,
            vec![
                "Ack: stop paging, keep watching".to_string(),
                "Ack and assign the fix to sous".to_string(),
                "Assign the fix, keep watching".to_string(),
                "Run the check now: a PASS closes this".to_string()
            ]
        );
        assert_eq!(q.type_option, Some(5));
    }

    #[test]
    fn report_in_the_tenant_language() {
        let mut k = Kit::new();
        k.cfg.tenants[0].language = Some(crate::lang::Lang::Ru);
        reporting(&k);
        report(
            &k.ctx(Some("ps")),
            "server/disk",
            "замок остался",
            Some("снять замок"),
        )
        .unwrap();
        let s = state(&k);
        // The note keeps kitchen's own `Fix:` marker; the pass text is Russian.
        assert_eq!(s.note.as_deref(), Some("замок остался\nFix: снять замок"));
        let q = k.ledger.question(s.report_qid.unwrap()).unwrap().unwrap();
        assert_eq!(
            q.text,
            "сушеф t о server/disk: замок остался\nИсправление: снять замок"
        );
        assert_eq!(q.options, crate::lang::Lang::Ru.report_options(true));
    }

    #[test]
    fn report_after_recovery_only_notes() {
        let k = Kit::new();
        reporting(&k);
        k.ledger
            .put_check_state(&CheckState::new("t", "server", "disk"))
            .unwrap();
        let out = report(&k.ctx(Some("ps")), "server/disk", "was a blip", None).unwrap();
        assert!(out.contains("noted; the check is green"), "{out}");
        let s = state(&k);
        assert_eq!(
            (s.note.as_deref(), s.report_qid),
            (Some("was a blip"), None)
        );
    }

    #[test]
    fn report_after_ack_only_notes() {
        let k = Kit::new();
        reporting(&k);
        k.ledger.ack_check("t", "server", "disk").unwrap();
        let out = report(&k.ctx(Some("ps")), "server/disk", "known", None).unwrap();
        assert!(out.contains("noted; the check is acked"), "{out}");
        assert_eq!(state(&k).report_qid, None);
    }

    #[test]
    fn report_replaces_an_open_escalation() {
        let k = Kit::new();
        let sous = reporting(&k);
        let esc = k
            .ledger
            .open_check_question("t", sous, "t/server/disk", "disk FAIL", &["a".into()])
            .unwrap();
        let mut s = state(&k);
        s.question_id = Some(esc);
        k.ledger.put_check_state(&s).unwrap();
        report(&k.ctx(Some("ps")), "server/disk", "found it", None).unwrap();
        assert_eq!(
            k.ledger.question(esc).unwrap().unwrap().status,
            crate::ledger::QStatus::Closed
        );
        assert_eq!(
            k.ledger.close_reason(esc).unwrap().as_deref(),
            Some("reported")
        );
        let r = state(&k).report_qid.unwrap();
        assert_ne!(r, esc);
        assert!(k.ledger.question(r).unwrap().unwrap().status.is_open());
    }

    #[test]
    fn a_report_question_has_its_own_key() {
        // A new escalation of the check must not get the open report question back
        // (insert-or-get by `check_key`).
        let k = Kit::new();
        let sous = reporting(&k);
        report(&k.ctx(Some("ps")), "server/disk", "found it", None).unwrap();
        let r = state(&k).report_qid.unwrap();
        let esc = k
            .ledger
            .open_check_question("t", sous, "t/server/disk", "disk FAIL", &["a".into()])
            .unwrap();
        assert_ne!(esc, r);
        assert_eq!(
            k.ledger.check_key(r).unwrap().as_deref(),
            Some("t/server/disk report")
        );
    }

    #[test]
    fn second_report_replaces_the_first() {
        let k = Kit::new();
        reporting(&k);
        report(&k.ctx(Some("ps")), "server/disk", "first", None).unwrap();
        let first = state(&k).report_qid.unwrap();
        report(&k.ctx(Some("ps")), "server/disk", "second", None).unwrap();
        let second = state(&k).report_qid.unwrap();
        assert_ne!(first, second);
        assert_eq!(
            k.ledger.question(first).unwrap().unwrap().status,
            crate::ledger::QStatus::Closed
        );
        assert_eq!(
            k.ledger.question(second).unwrap().unwrap().text,
            "sous t on server/disk: second"
        );
    }

    #[test]
    fn report_on_a_never_escalated_check_and_by_job_alone() {
        let k = Kit::new();
        reporting(&k);
        k.ledger
            .put_check_state(&CheckState {
                streak: 1,
                verdict: Verdict::Fail,
                ..CheckState::new("t", "daily-wrap", "daily-wrap!run")
            })
            .unwrap();
        report(&k.ctx(Some("ps")), "daily-wrap", "did not start", None).unwrap();
        let s = k
            .ledger
            .check_state("t", "daily-wrap", "daily-wrap!run")
            .unwrap()
            .unwrap();
        assert!(s.question_id.is_none() && s.report_qid.is_some());
        // `server` has two checks: the job alone reports its bad one (disk), not green cpu.
        report(&k.ctx(Some("ps")), "server", "x", None).unwrap();
        assert!(state(&k).report_qid.is_some());
        assert_eq!(cpu(&k).report_qid, None);
        k.ledger
            .put_check_state(&CheckState::new("t", "server", "disk"))
            .unwrap();
        // None bad: the job alone is ambiguous.
        assert_eq!(
            exit_code(&report(&k.ctx(Some("ps")), "server", "x", None).unwrap_err()),
            Some(1)
        );
    }

    /// `t/server/disk` and `t/server/cpu` both failing.
    fn two_bad(k: &Kit) {
        reporting(k);
        k.ledger
            .put_check_state(&CheckState {
                streak: 2,
                verdict: Verdict::Fail,
                ..CheckState::new("t", "server", "cpu")
            })
            .unwrap();
    }

    fn cpu(k: &Kit) -> CheckState {
        k.ledger.check_state("t", "server", "cpu").unwrap().unwrap()
    }

    #[test]
    fn one_finding_on_several_checks_is_one_question() {
        // Found live: nova's sous reported four checks of `security-audit` with one note, and
        // the pass got four questions with the same text.
        let k = Kit::new();
        two_bad(&k);
        report(
            &k.ctx(Some("ps")),
            "server/disk",
            "one cause",
            Some("fix it"),
        )
        .unwrap();
        let out = report(
            &k.ctx(Some("ps")),
            "server/cpu",
            "one cause",
            Some("fix it"),
        )
        .unwrap();
        let q = state(&k).report_qid.unwrap();
        assert_eq!(cpu(&k).report_qid, Some(q), "{out}");
        assert!(out.contains(&format!("pass #{q}")), "{out}");
        let open: Vec<_> = k
            .ledger
            .open_questions()
            .unwrap()
            .into_iter()
            .filter(|x| x.status.is_open())
            .collect();
        assert_eq!(open.len(), 1, "{open:?}");
        assert_eq!(
            open[0].text,
            "sous t on server (cpu, disk): one cause\nFix: fix it"
        );
    }

    #[test]
    fn different_findings_stay_apart() {
        let k = Kit::new();
        two_bad(&k);
        report(&k.ctx(Some("ps")), "server/disk", "disk full", None).unwrap();
        report(&k.ctx(Some("ps")), "server/cpu", "a runaway job", None).unwrap();
        assert_ne!(state(&k).report_qid, cpu(&k).report_qid);
    }

    #[test]
    fn report_by_job_covers_its_bad_checks() {
        let k = Kit::new();
        two_bad(&k);
        report(&k.ctx(Some("ps")), "server", "one cause", None).unwrap();
        let q = state(&k).report_qid.unwrap();
        assert_eq!(cpu(&k).report_qid, Some(q));
        assert_eq!(
            k.ledger.question(q).unwrap().unwrap().text,
            "sous t on server (cpu, disk): one cause"
        );
    }

    #[test]
    fn a_check_reported_apart_leaves_the_shared_question() {
        let k = Kit::new();
        two_bad(&k);
        report(&k.ctx(Some("ps")), "server", "one cause", None).unwrap();
        let shared = state(&k).report_qid.unwrap();
        report(
            &k.ctx(Some("ps")),
            "server/disk",
            "no, disk is its own thing",
            None,
        )
        .unwrap();
        let q = k.ledger.question(shared).unwrap().unwrap();
        assert!(q.status.is_open(), "cpu still stands on it");
        assert_eq!(q.text, "sous t on server/cpu: one cause");
        assert_ne!(state(&k).report_qid, Some(shared));
    }

    #[test]
    fn ack_unknown_check_is_refused() {
        let k = Kit::new();
        jobs(&k);
        assert_eq!(
            exit_code(&ack(&k.ctx(None), "t/nope").unwrap_err()),
            Some(1)
        );
        assert_eq!(
            exit_code(&ack(&k.ctx(None), "t/server/nope").unwrap_err()),
            Some(1)
        );
    }

    #[test]
    fn validate_prints_next_runs_or_the_error() {
        let k = Kit::new();
        let dir = k.cfg.tenants[0].root.join(".kitchen");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("checks.toml"),
            "[[job]]\nid = \"server\"\ncommand = [\"sh\"]\nschedule = \"every 15m\"\n",
        )
        .unwrap();
        let out = validate(&k.ctx(None), "t").unwrap();
        assert!(out.contains("server  check  every 15m"), "{out}");
        assert_eq!(
            out.lines().filter(|l| l.starts_with("    20")).count(),
            5,
            "{out}"
        );
        std::fs::write(dir.join("checks.toml"), "[[job").unwrap();
        assert_eq!(
            exit_code(&validate(&k.ctx(None), "t").unwrap_err()),
            Some(1)
        );
    }

    const DRIFT: &str =
        "[[job]]\nid = \"drift\"\nprompt = \"Weekly drift review.\"\nschedule = \"0 9 * * 1\"\n";

    /// The home `kitchen.toml` with a chef job, and a delivery run for it.
    fn chef_run(k: &Kit) -> i64 {
        std::fs::create_dir_all(&k.cfg.home).unwrap();
        std::fs::write(k.cfg.home.join("kitchen.toml"), DRIFT).unwrap();
        k.ledger
            .begin_run(
                "chef",
                "drift",
                Purpose::Deliver,
                Phase::Script,
                None,
                false,
            )
            .unwrap()
    }

    fn last_prompt(k: &Kit) -> (String, String) {
        let chef = k.ledger.chef().unwrap().unwrap();
        k.ledger.prompts_to(chef.id).unwrap().pop().unwrap()
    }

    #[test]
    fn deliver_prompts_the_running_chef_from_kitchen() {
        let k = Kit::new();
        let run = chef_run(&k);
        crate::commands::setup::chef_say(&k.ctx(None), "hello").unwrap();
        let chef = k.ledger.chef().unwrap().unwrap();
        deliver(&k.ctx(None), run).unwrap();
        let (from, text) = last_prompt(&k);
        assert_eq!(from, "kitchen");
        assert!(
            text.starts_with("Scheduled run of job `drift` (routine)")
                && text.contains("Weekly drift review."),
            "{text}"
        );
        assert!(!text.contains("Run directory"), "{text}");
        assert!(
            k.api
                .calls()
                .iter()
                .any(|c| c.starts_with(&format!("agent_prompt {} Scheduled run", chef.pane_id)))
        );
    }

    #[test]
    fn deliver_wakes_an_asleep_chef() {
        let k = Kit::new();
        let run = chef_run(&k);
        crate::commands::setup::start_chef(&k.ctx(None)).unwrap();
        let chef = k.ledger.chef().unwrap().unwrap();
        k.ledger.set_session(chef.id, "s-chef").unwrap();
        k.api.set_agent(&chef.pane_id, None);
        deliver(&k.ctx(None), run).unwrap();
        assert!(
            k.api
                .calls()
                .iter()
                .any(|c| c.contains("--resume 's-chef'")),
            "{:#?}",
            k.api.calls()
        );
        assert_eq!(last_prompt(&k).0, "kitchen");
    }

    #[test]
    fn deliver_starts_a_fresh_chef_and_logs_the_prompt() {
        let k = Kit::new();
        let run = chef_run(&k);
        deliver(&k.ctx(None), run).unwrap();
        let launch = k
            .api
            .calls()
            .into_iter()
            .find(|c| c.starts_with("send_text"))
            .unwrap();
        assert!(
            launch.contains("/kitchen-chef Scheduled run of job `drift`"),
            "{launch}"
        );
        let (from, text) = last_prompt(&k);
        assert_eq!(from, "kitchen");
        assert!(text.starts_with("Scheduled run of job `drift`"), "{text}");
    }

    #[test]
    fn deliver_refuses_tenant_runs_and_repeats() {
        let k = Kit::new();
        let run = chef_run(&k);
        let tenant_run = k
            .ledger
            .begin_run("t", "server", Purpose::Script, Phase::Script, None, false)
            .unwrap();
        assert!(deliver(&k.ctx(None), tenant_run).is_err());
        deliver(&k.ctx(None), run).unwrap();
        let e = deliver(&k.ctx(None), run).unwrap_err().to_string();
        assert!(e.contains("already delivered"), "{e}");
        assert!(deliver(&k.ctx(None), 999).is_err());
    }

    #[test]
    fn agents_cannot_pause_jobs() {
        let k = Kit::new();
        jobs(&k);
        k.agent(Role::Sous, "ps");
        assert!(pause(&k.ctx(Some("ps")), "t/server", true).is_err());
        assert!(pause(&k.ctx(Some("ps")), "*", true).is_err());
        assert!(pause(&k.ctx(Some("ps")), "t", true).is_err());
        assert!(run(&k.ctx(Some("ps")), "t/server").is_err());
        assert!(ack(&k.ctx(Some("ps")), "t/disk").is_err());
        assert_eq!(k.ledger.holds().unwrap(), crate::ledger::Holds::default());
    }

    #[test]
    fn pause_levels_by_target() {
        let k = Kit::new();
        jobs(&k);
        let c = k.ctx(None);
        assert_eq!(pause(&c, "*", true).unwrap(), "all checks paused");
        assert!(k.ledger.holds().unwrap().all().is_some());
        assert_eq!(pause(&c, "t", true).unwrap(), "t paused");
        assert!(k.ledger.holds().unwrap().tenant("t").is_some());
        assert_eq!(
            pause(&c, "t/server/disk", true).unwrap(),
            "t/server/disk paused"
        );
        assert!(
            k.ledger
                .holds()
                .unwrap()
                .check("t", "server", "disk")
                .is_some()
        );
        assert_eq!(pause(&c, "*", false).unwrap(), "all checks resumed");
        assert_eq!(pause(&c, "t", false).unwrap(), "t resumed");
        assert_eq!(
            pause(&c, "t/server/disk", false).unwrap(),
            "t/server/disk resumed"
        );
        assert_eq!(k.ledger.holds().unwrap(), crate::ledger::Holds::default());
    }

    #[test]
    fn pause_of_an_unknown_tenant_or_job_exits_1() {
        let k = Kit::new();
        jobs(&k);
        let c = k.ctx(None);
        assert_eq!(exit_code(&pause(&c, "nope", true).unwrap_err()), Some(1));
        assert_eq!(
            exit_code(&pause(&c, "t/nope/disk", true).unwrap_err()),
            Some(1)
        );
        assert_eq!(
            exit_code(&pause(&c, "t/server/", true).unwrap_err()),
            Some(1)
        );
    }

    #[test]
    fn list_shows_holds() {
        let k = Kit::new();
        jobs(&k);
        let c = k.ctx(None);
        pause(&c, "*", true).unwrap();
        pause(&c, "t", true).unwrap();
        pause(&c, "t/server/disk", true).unwrap();
        let out = list(&c, None).unwrap();
        assert!(out.starts_with("paused: all since "), "{out}");
        assert!(out.contains("\npaused: t since "), "{out}");
        assert!(
            out.contains("disk FAIL ×") && out.contains(" (paused)"),
            "{out}"
        );
    }
}
