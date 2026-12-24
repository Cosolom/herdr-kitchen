//! The language of what a human reads on the pass (spec 2026-12-03-kitchen-language).
//!
//! `language = "ru" | "en"` in `[defaults]` or a `[[tenant]]`: kitchen writes its own pass
//! texts (escalations, triage, sous reports, their options) in it, and tells the agents to
//! write theirs in it. Unset: kitchen writes English, agents follow the human. Prompts and
//! briefs for the agents stay English: they are for the model.

use serde::Deserialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    #[default]
    En,
    Ru,
}

impl Lang {
    /// The language's English name, as an agent's instruction spells it.
    pub fn name(self) -> &'static str {
        match self {
            Lang::En => "English",
            Lang::Ru => "Russian",
        }
    }

    fn ru(self) -> bool {
        self == Lang::Ru
    }

    /// Options of an escalation question: hand to the sous, ack.
    pub fn escalation_options(self, tenant: &str) -> Vec<String> {
        if self.ru() {
            vec![format!("Поручить сушефу {tenant}"), self.ack().into()]
        } else {
            vec![format!("Ask sous {tenant} to handle it"), self.ack().into()]
        }
    }

    pub fn ack(self) -> &'static str {
        if self.ru() {
            "Принять: не дёргать, наблюдать дальше"
        } else {
            "Ack: stop paging, keep watching"
        }
    }

    /// The button of a notice with no options (`kitchen notice`).
    pub fn notice_read(self) -> &'static str {
        if self.ru() {
            "Ознакомлен"
        } else {
            "Got it"
        }
    }

    /// Options of a sous report question: ack, with a fix also ack + assign and assign alone,
    /// and last a run of the job now.
    pub fn report_options(self, fix: bool) -> Vec<String> {
        let mut o = vec![self.ack().to_string()];
        if fix {
            if self.ru() {
                o.extend([
                    "Принять и поручить исправление сушефу".into(),
                    "Поручить исправление, наблюдать дальше".into(),
                ]);
            } else {
                o.extend([
                    "Ack and assign the fix to sous".into(),
                    "Assign the fix, keep watching".into(),
                ]);
            }
        }
        o.push(
            if self.ru() {
                "Запустить проверку сейчас: PASS закроет вопрос"
            } else {
                "Run the check now: a PASS closes this"
            }
            .into(),
        );
        o
    }

    /// A sous's proposal on the pass (`kitchen propose`).
    /// `thread` is an existing session to bring back as the cook: (session id, cook name).
    pub fn proposal_text(
        self,
        tenant: &str,
        task: &str,
        title: &str,
        why: &str,
        thread: Option<(&str, &str)>,
    ) -> String {
        let mut s = if self.ru() {
            format!("сушеф {tenant} предлагает повара: {task} {title} — {why}")
        } else {
            format!("sous {tenant} proposes a cook: {task} {title} — {why}")
        };
        if let Some((session, cook)) = thread {
            if self.ru() {
                s.push_str(&format!(" (существующий тред {session}, повар {cook})"));
            } else {
                s.push_str(&format!(" (existing thread {session}, cook {cook})"));
            }
        }
        s
    }

    /// A proposal's options, in this order: hire, do it yourself, not needed.
    pub fn proposal_options(self) -> Vec<String> {
        if self.ru() {
            vec![
                "Нанять повара".into(),
                "Сделай сам".into(),
                "Не нужно".into(),
            ]
        } else {
            vec![
                "Hire a cook".into(),
                "Do it yourself".into(),
                "Not needed".into(),
            ]
        }
    }

    /// The sous's report note when it declines a check's fix.
    pub fn declined_note(self, task: &str, why: &str) -> String {
        if self.ru() {
            format!("отказался от {task}: {why}")
        } else {
            format!("declined {task}: {why}")
        }
    }

    /// What the chef hears when a sous declines a task.
    pub fn declined_text(self, tenant: &str, task: &str, why: &str) -> String {
        if self.ru() {
            format!(
                "Сушеф {tenant} отказался от {task}: {why}. Передай задачу другому тенанту или скажи автору."
            )
        } else {
            format!(
                "sous {tenant} declined {task}: {why}. Hand it to another tenant or tell the author."
            )
        }
    }

    /// The text of a sous report question. `note` is the sous's note, `fix` its fix if any.
    /// One finding on one check (`job/check`) or on several of the job (`job (a, b)`).
    pub fn report_text(
        self,
        tenant: &str,
        job: &str,
        checks: &[&str],
        note: &str,
        fix: Option<&str>,
    ) -> String {
        let (who, fix_word) = if self.ru() {
            (format!("сушеф {tenant} о"), "Исправление")
        } else {
            (format!("sous {tenant} on"), "Fix")
        };
        let what = match checks {
            [c] => format!("{job}/{c}"),
            _ => format!("{job} ({})", checks.join(", ")),
        };
        match fix {
            Some(f) => format!("{who} {what}: {note}\n{fix_word}: {f}"),
            None => format!("{who} {what}: {note}"),
        }
    }

    /// Options of a triage question: ok, fail.
    pub fn triage_options(self) -> Vec<String> {
        if self.ru() {
            vec![
                "ok: делать ничего не надо, прогон считается PASS".into(),
                "fail: нужно исправление, запускается лестница".into(),
            ]
        } else {
            vec![
                "ok: nothing to do, this run counts as PASS".into(),
                "fail: it needs a fix, the ladder starts".into(),
            ]
        }
    }

    /// The pass question for a WARN nobody triaged in an hour.
    pub fn triage_question(
        self,
        tenant: &str,
        job: &str,
        check: &str,
        since: &str,
        message: &str,
    ) -> String {
        if self.ru() {
            format!(
                "{tenant} › {job}: проверка `{check}` в WARN с {since}, за час никто не разобрал: {message}"
            )
        } else {
            format!(
                "{tenant} › {job}: check `{check}` is WARN since {since} and nobody triaged it in an hour: {message}"
            )
        }
    }

    /// One bad check: "`disk` FAIL 2 time(s) in a row: 93% used".
    pub fn bad_check(self, check: &str, verdict: &str, streak: u32, message: &str) -> String {
        if self.ru() {
            format!("`{check}` {verdict} {streak} раз(а) подряд: {message}")
        } else {
            format!("`{check}` {verdict} {streak} time(s) in a row: {message}")
        }
    }

    /// One bad check as a sentence: "check `disk` is FAIL 2 time(s) in a row: 93% used".
    pub fn bad_check_line(self, check: &str, verdict: &str, streak: u32, message: &str) -> String {
        if self.ru() {
            format!("проверка `{check}` {verdict} {streak} раз(а) подряд: {message}")
        } else {
            format!("check `{check}` is {verdict} {streak} time(s) in a row: {message}")
        }
    }

    /// The head of a question on several bad checks of one job.
    pub fn bad_checks(self, n: usize) -> String {
        if self.ru() {
            format!("плохих проверок: {n}")
        } else {
            format!("{n} checks are bad")
        }
    }

    /// The head of the question when a verification run after a fix is still bad.
    pub fn fix_did_not_hold(self) -> &'static str {
        if self.ru() {
            "исправление не помогло: проверочный прогон после исправления повара всё ещё плохой"
        } else {
            "fix did not hold: the verification run after the cook's fix is still bad"
        }
    }

    pub fn no_sous(self) -> &'static str {
        if self.ru() {
            "(нет сушефа, эскалировать некому)"
        } else {
            "(no sous to escalate to)"
        }
    }

    /// The rule an agent follows for everything a human reads. `None`: the human's language.
    pub fn agent_rule(lang: Option<Lang>) -> String {
        let which = match lang {
            Some(l) => format!("in **{}** (kitchen's `language` setting), whatever language the brief or the prompts are in", l.name()),
            None => "in the language your user instructions ask for; if they name none, in the language the human writes in".into(),
        };
        format!(
            "Write everything the human reads {which}: chat messages, questions to the human and their options, \
             `kitchen jobs report --note/--fix` / `kitchen jobs triage --why` texts, summaries. \
             Files (code, comments, docs, commits) and tracker entries follow the repository's rules."
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_texts_are_unchanged() {
        let l = Lang::En;
        assert_eq!(
            l.escalation_options("t"),
            vec!["Ask sous t to handle it", "Ack: stop paging, keep watching"]
        );
        assert_eq!(
            l.report_options(false),
            vec![
                "Ack: stop paging, keep watching",
                "Run the check now: a PASS closes this"
            ]
        );
        assert_eq!(l.report_options(true).len(), 4);
        assert_eq!(
            l.report_text("t", "j", &["c"], "n", Some("f")),
            "sous t on j/c: n\nFix: f"
        );
        assert_eq!(
            l.bad_check("disk", "FAIL", 2, "93%"),
            "`disk` FAIL 2 time(s) in a row: 93%"
        );
    }

    #[test]
    fn russian_texts() {
        let l = Lang::Ru;
        assert_eq!(l.escalation_options("acme")[0], "Поручить сушефу acme");
        assert_eq!(l.report_options(true).len(), 4);
        assert!(l.report_options(false)[1].starts_with("Запустить проверку"));
        assert_eq!(
            l.report_text("t", "j", &["c"], "n", Some("f")),
            "сушеф t о j/c: n\nИсправление: f"
        );
        assert!(
            l.triage_options()[0].starts_with("ok:") && l.triage_options()[1].starts_with("fail:")
        );
    }

    #[test]
    fn agent_rule_names_the_language() {
        assert!(Lang::agent_rule(Some(Lang::Ru)).contains("**Russian**"));
        assert!(Lang::agent_rule(None).contains("the language the human writes in"));
        assert!(Lang::agent_rule(Some(Lang::Ru)).contains("kitchen jobs report --note"));
    }

    #[test]
    fn parses_from_toml() {
        #[derive(Deserialize)]
        struct T {
            language: Lang,
        }
        assert_eq!(
            toml::from_str::<T>("language = \"ru\"").unwrap().language,
            Lang::Ru
        );
        assert!(toml::from_str::<T>("language = \"de\"").is_err());
    }
}
