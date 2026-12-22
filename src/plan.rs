//! Staffing plan file a sous submits in `plan` autonomy (TOML, `[[item]]` per cook).

use serde::Deserialize;

/// A plan item; `name` is the cook's composed `<ref or task> <short>`.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanItemIn {
    pub task: String,
    pub title: Option<String>,
    pub name: String,
    pub model: Option<String>,
    pub note: Option<String>,
}

/// An item as written: `ref` (optional) and `short` name the cook; `name` is the old key.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawItem {
    task: String,
    #[serde(default)]
    title: Option<String>,
    #[serde(default, rename = "ref")]
    r#ref: Option<String>,
    #[serde(default)]
    short: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    note: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PlanFile {
    #[serde(default)]
    item: Vec<RawItem>,
}

fn item(r: RawItem) -> anyhow::Result<PlanItemIn> {
    if r.name.is_some() {
        anyhow::bail!(
            "item {}: `name` is gone; use ref and short (the cook is named `<ref> <short>`)",
            r.task
        );
    }
    let Some(short) = r.short else {
        anyhow::bail!("item {}: pass short = \"<2-4 words>\"", r.task)
    };
    let short = crate::names::short(&short)?;
    if let Some(x) = &r.r#ref {
        crate::names::check_ref(x)?;
    }
    let name = crate::names::compose(r.r#ref.as_deref().unwrap_or(&r.task), &short);
    Ok(PlanItemIn {
        task: r.task,
        title: r.title,
        name,
        model: r.model,
        note: r.note,
    })
}

pub const MAX_ITEMS: usize = 9;

/// An item as people read it: the cook's name when it leads with the task (`T-1 fixer`),
/// else `<task> as <name>` (`fix-x as DOC-2 docs`).
pub fn item_label(task: &str, name: &str) -> String {
    if crate::names::matches(name, task) {
        name.to_string()
    } else {
        format!("{task} as {name}")
    }
}

/// Parse and validate a plan: 1–9 items, safe cook names and models, no task twice.
pub fn parse(text: &str) -> anyhow::Result<Vec<PlanItemIn>> {
    let file: PlanFile = toml::from_str(text)?;
    if file.item.is_empty() {
        anyhow::bail!("the plan has no [[item]]");
    }
    // The board toggles items with keys 1-9; a longer plan could not be decided item by item.
    if file.item.len() > MAX_ITEMS {
        anyhow::bail!("a plan has at most {MAX_ITEMS} items; split it");
    }
    let items = file
        .item
        .into_iter()
        .map(item)
        .collect::<anyhow::Result<Vec<_>>>()?;
    let mut seen = std::collections::HashSet::new();
    for it in &items {
        if it.task.trim().is_empty() {
            anyhow::bail!("an item has an empty task");
        }
        if !seen.insert(it.task.as_str()) {
            anyhow::bail!("task {} appears twice", it.task);
        }
        if let Some(m) = &it.model
            && !crate::commands::safe_token(m)
        {
            anyhow::bail!("invalid model {m:?}");
        }
    }
    Ok(items)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_items() {
        let items = parse(
            "[[item]]\ntask = \"T-1\"\ntitle = \"Fix\"\nshort = \"fixer\"\nmodel = \"sonnet\"\n\
             [[item]]\ntask = \"fix-x\"\nref = \"DOC-2\"\nshort = \"Docs update\"\n",
        )
        .unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].model.as_deref(), Some("sonnet"));
        assert_eq!(items[0].name, "T-1 fixer");
        assert_eq!(items[1].name, "DOC-2 docs-update");
        assert_eq!(items[1].title, None);
    }

    #[test]
    fn plan_item_needs_ref_short_not_name() {
        let err = parse("[[item]]\ntask = \"T\"\nname = \"a\"\n")
            .unwrap_err()
            .to_string();
        assert!(err.contains("use ref and short"), "{err}");
        let err = parse("[[item]]\ntask = \"T\"\n").unwrap_err().to_string();
        assert!(err.contains("short"), "{err}");
    }

    #[test]
    fn rejects_bad_plans() {
        assert!(parse("").is_err(), "empty");
        assert!(
            parse("[[item]]\ntask = \"T\"\nshort = \"a\"\n[[item]]\ntask = \"T\"\nshort = \"b\"\n")
                .is_err()
        );
        assert!(
            parse("[[item]]\ntask = \"T\"\nref = \"a b\"\nshort = \"a\"\n").is_err(),
            "ref"
        );
        assert!(
            parse("[[item]]\ntask = \"T\"\nshort = \"a b c d e\"\n").is_err(),
            "short"
        );
        assert!(
            parse("[[item]]\ntask = \"T\"\nshort = \"a\"\nmodel = \"x; rm\"\n").is_err(),
            "model"
        );
        assert!(
            parse("[[item]]\ntask = \"T\"\nshort = \"a\"\ncost = 3\n").is_err(),
            "unknown field"
        );
    }

    #[test]
    fn at_most_nine_items() {
        let plan = |n: usize| {
            (1..=n)
                .map(|i| format!("[[item]]\ntask = \"T-{i}\"\nshort = \"c{i}\"\n"))
                .collect::<String>()
        };
        assert_eq!(parse(&plan(9)).unwrap().len(), 9);
        let err = parse(&plan(10)).unwrap_err().to_string();
        assert!(err.contains("at most 9"), "{err}");
    }
}
