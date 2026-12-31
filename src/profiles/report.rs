//! What a profile's trial shows: the cooks that got it against its control group. A difference is
//! named only when chance is an unlikely cause of it.

use crate::lang::Lang;
use crate::ledger::TrialRow;

/// Ended first tasks each group needs before the numbers are worth a report.
pub const ENOUGH: usize = 15;

/// |z| from which a difference is named (chance alone gives it one time in twenty).
const Z: f64 = 1.96;

/// One group's ended tasks.
#[derive(Debug, Default)]
struct Group {
    ended: usize,
    open: usize,
    accepted: usize,
    unfinished: usize,
    reworked: usize,
    questions: Vec<f64>,
    cost: Vec<f64>,
    minutes: Vec<f64>,
    ctx: Vec<f64>,
}

impl Group {
    fn of(rows: &[TrialRow], got: bool) -> Self {
        let mut g = Self::default();
        for r in rows.iter().filter(|r| r.got == got) {
            if r.status == "in progress" {
                g.open += 1;
                continue;
            }
            g.ended += 1;
            g.accepted += usize::from(r.accepted);
            g.unfinished += usize::from(r.status != "done");
            g.reworked += usize::from(r.reworked);
            g.questions.push(f64::from(r.questions));
            g.cost.extend(r.cost_usd);
            g.minutes.extend(r.minutes);
            g.ctx.extend(r.ctx_peak_k.map(|k| k as f64));
        }
        g
    }
}

/// Ended tasks of the smaller group.
pub fn smaller(rows: &[TrialRow]) -> usize {
    Group::of(rows, true)
        .ended
        .min(Group::of(rows, false).ended)
}

fn median(v: &[f64]) -> Option<f64> {
    let mut v = v.to_vec();
    v.sort_by(f64::total_cmp);
    let mid = v.len() / 2;
    Some(if v.len() % 2 == 1 {
        v[mid]
    } else {
        (v.get(mid.checked_sub(1)?)? + v[mid]) / 2.0
    })
}

fn mean(v: &[f64]) -> Option<f64> {
    (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64)
}

/// z of two shares, `a` of `n` against `b` of `m`; positive: the first is larger.
fn z_shares(a: usize, n: usize, b: usize, m: usize) -> f64 {
    if n == 0 || m == 0 {
        return 0.0;
    }
    let (n, m) = (n as f64, m as f64);
    let p = (a + b) as f64 / (n + m);
    let sd = (p * (1.0 - p) * (1.0 / n + 1.0 / m)).sqrt();
    if sd == 0.0 {
        0.0
    } else {
        (a as f64 / n - b as f64 / m) / sd
    }
}

/// z of Mann-Whitney's test, corrected for ties; positive: the values of `a` run larger.
fn z_ranks(a: &[f64], b: &[f64]) -> f64 {
    let (n, m) = (a.len() as f64, b.len() as f64);
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let mut all: Vec<(f64, bool)> = a
        .iter()
        .map(|v| (*v, true))
        .chain(b.iter().map(|v| (*v, false)))
        .collect();
    all.sort_by(|x, y| x.0.total_cmp(&y.0));
    let (mut ranks, mut ties, mut i) = (0.0, 0.0, 0);
    while i < all.len() {
        let len = all[i..].iter().take_while(|x| x.0 == all[i].0).count();
        let t = len as f64;
        let ours = all[i..i + len].iter().filter(|x| x.1).count() as f64;
        ranks += ours * (i as f64 + (t + 1.0) / 2.0);
        ties += t * t * t - t;
        i += len;
    }
    let total = n + m;
    let sd = if total > 1.0 {
        (n * m / 12.0 * (total + 1.0 - ties / (total * (total - 1.0)))).sqrt()
    } else {
        0.0
    };
    if sd == 0.0 {
        0.0
    } else {
        (ranks - n * (n + 1.0) / 2.0 - n * m / 2.0) / sd
    }
}

/// A line of the table: what it counts, both values, z, whether more is better, quality or cost.
struct Line {
    name: &'static str,
    ours: String,
    full: String,
    z: f64,
    more_is_better: bool,
    quality: bool,
}

impl Line {
    fn better(&self) -> Option<bool> {
        (self.z.abs() >= Z).then_some((self.z > 0.0) == self.more_is_better)
    }
}

/// The report's text (markdown); its first paragraph is the outcome.
pub fn text(lang: Lang, profile: &str, rows: &[TrialRow]) -> String {
    let ru = lang == Lang::Ru;
    let t = |en: &'static str, r: &'static str| if ru { r } else { en };
    let (a, b) = (Group::of(rows, true), Group::of(rows, false));
    let share = |x: usize, n: usize| match n {
        0 => "—".to_string(),
        _ => format!("{:.0}% ({x})", 100.0 * x as f64 / n as f64),
    };
    let of = |f: fn(&Group) -> usize| {
        (
            share(f(&a), a.ended),
            share(f(&b), b.ended),
            z_shares(f(&a), a.ended, f(&b), b.ended),
        )
    };
    let num = |v: Option<f64>, digits: usize, unit: &str| {
        v.map_or("—".to_string(), |v| format!("{v:.digits$}{unit}"))
    };
    let line = |name, (ours, full, z), more_is_better, quality| Line {
        name,
        ours,
        full,
        z,
        more_is_better,
        quality,
    };
    let lines = [
        line(
            t("accepted by the sous", "принято сушефом"),
            of(|g| g.accepted),
            true,
            true,
        ),
        line(
            t("not finished", "не доведено до конца"),
            of(|g| g.unfinished),
            false,
            true,
        ),
        line(
            t("taken up again after done", "переделано после «готово»"),
            of(|g| g.reworked),
            false,
            true,
        ),
        line(
            t("questions to you, mean", "вопросов к тебе, среднее"),
            (
                num(mean(&a.questions), 1, ""),
                num(mean(&b.questions), 1, ""),
                z_ranks(&a.questions, &b.questions),
            ),
            false,
            true,
        ),
        line(
            t("cost, median", "стоимость, медиана"),
            (
                num(median(&a.cost), 2, " $"),
                num(median(&b.cost), 2, " $"),
                z_ranks(&a.cost, &b.cost),
            ),
            false,
            false,
        ),
        line(
            t("time, median", "время, медиана"),
            (
                num(median(&a.minutes), 0, t(" min", " мин")),
                num(median(&b.minutes), 0, t(" min", " мин")),
                z_ranks(&a.minutes, &b.minutes),
            ),
            false,
            false,
        ),
        line(
            t("context peak, median", "пик контекста, медиана"),
            (
                num(median(&a.ctx), 0, "k"),
                num(median(&b.ctx), 0, "k"),
                z_ranks(&a.ctx, &b.ctx),
            ),
            false,
            false,
        ),
    ];
    let verdict = |quality: bool| {
        let named = |good: bool| {
            lines
                .iter()
                .filter(|l| l.quality == quality && l.better() == Some(good))
                .map(|l| l.name)
                .collect::<Vec<_>>()
                .join(", ")
        };
        let (better, worse) = (named(true), named(false));
        let mut out = vec![];
        if !worse.is_empty() {
            out.push(format!("{profile} {}: {worse}", t("is worse", "хуже")));
        }
        if !better.is_empty() {
            out.push(format!("{profile} {}: {better}", t("is better", "лучше")));
        }
        if out.is_empty() {
            out.push(t("no difference seen", "разницы не видно").into());
        }
        out.join("; ")
    };
    let mut out = format!(
        "**{}:** {}.\n**{}:** {}.\n\n",
        t("Quality", "Качество"),
        verdict(true),
        t("Economy", "Экономия"),
        verdict(false)
    );
    if smaller(rows) < ENOUGH {
        out.push_str(&if ru {
            format!(
                "Поваров мало ({} и {}): выводы ненадёжны.\n\n",
                a.ended, b.ended
            )
        } else {
            format!(
                "Few cooks ({} and {}): take this with care.\n\n",
                a.ended, b.ended
            )
        });
    }
    out.push_str(&format!(
        "| | {profile} | full |\n|---|---|---|\n| {} | {} | {} |\n",
        t("cooks finished", "закончили поваров"),
        a.ended,
        b.ended
    ));
    for l in &lines {
        out.push_str(&format!("| {} | {} | {} |\n", l.name, l.ours, l.full));
    }
    out.push('\n');
    out.push_str(&if ru {
        format!(
            "Обе группы из задач, которые сушефы сочли подходящими для {profile}; каждую вторую кухня \
             запустила как full. Ещё в работе: {} и {}. Разница названа, только если случайность \
             маловероятна. Качество самого кода эти числа не показывают.",
            a.open, b.open
        )
    } else {
        format!(
            "Both groups are tasks the sous found fit for {profile}; kitchen started every other one as \
             full. Still at work: {} and {}. A difference is named only when chance is an unlikely \
             cause. These numbers do not show how good the code is.",
            a.open, b.open
        )
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(got: bool, n: usize, each: impl Fn(usize) -> TrialRow) -> Vec<TrialRow> {
        (0..n).map(|i| TrialRow { got, ..each(i) }).collect()
    }

    fn row(cost: f64) -> TrialRow {
        TrialRow {
            got: true,
            status: "done".into(),
            accepted: true,
            reworked: false,
            questions: 1,
            cost_usd: Some(cost),
            ctx_peak_k: Some(100),
            minutes: Some(30.0),
        }
    }

    #[test]
    fn alike_groups_show_no_difference() {
        let mut r = rows(true, 20, |i| row(i as f64));
        r.extend(rows(false, 20, |i| row(i as f64)));
        let t = text(Lang::En, "lean", &r);
        assert!(
            t.starts_with("**Quality:** no difference seen.\n**Economy:** no difference seen."),
            "{t}"
        );
        assert!(t.contains("| cost, median | 9.50 $ | 9.50 $ |"), "{t}");
        assert!(!t.contains("Few cooks"), "{t}");
    }

    #[test]
    fn a_clear_difference_is_named_on_its_side() {
        let mut r = rows(true, 30, |i| TrialRow {
            reworked: i < 15,
            ..row(i as f64)
        });
        r.extend(rows(false, 30, |i| row(i as f64 + 20.0)));
        let t = text(Lang::En, "lean", &r);
        assert!(
            t.contains("**Quality:** lean is worse: taken up again after done."),
            "{t}"
        );
        assert!(
            t.contains("**Economy:** lean is better: cost, median."),
            "{t}"
        );
        let t = text(Lang::Ru, "lean", &r);
        assert!(t.contains("lean хуже: переделано после «готово»"), "{t}");
    }

    #[test]
    fn an_empty_group_prints() {
        let t = text(Lang::En, "lean", &rows(true, 1, |_| row(1.0)));
        assert!(t.contains("| accepted by the sous | 100% (1) | — |"), "{t}");
        assert!(t.contains("Few cooks (1 and 0)"), "{t}");
        assert!(!text(Lang::En, "lean", &[]).contains("NaN"));
    }

    #[test]
    fn cooks_at_work_are_counted_apart() {
        let r = rows(true, 3, |_| TrialRow {
            status: "in progress".into(),
            ..row(0.0)
        });
        assert_eq!(smaller(&r), 0);
        assert!(text(Lang::En, "lean", &r).contains("Still at work: 3 and 0"));
    }

    #[test]
    fn the_rank_test_matches_a_known_value() {
        // 1..5 against 6..10: U = 0, z = -12.5 / sqrt(25 * 11 / 12).
        let a: Vec<f64> = (1..=5).map(f64::from).collect();
        let b: Vec<f64> = (6..=10).map(f64::from).collect();
        assert!((z_ranks(&a, &b) + 2.611).abs() < 0.001);
        assert_eq!(z_ranks(&[1.0; 4], &[1.0; 4]), 0.0, "all ties");
    }
}
