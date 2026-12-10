use super::*;
use crate::paper_pipeline::whole::publication::bank::quote_spans;
use chrono::Datelike;

/// Read the same published work inventory used to bind collected source archives.
pub(super) fn works(root: &Path) -> Result<BTreeMap<String, Value>> {
    let path = root.join("works.json");
    if !path.try_exists()? {
        return Ok(BTreeMap::new());
    }
    let mut data = read(&path)?;
    let works = data["works"]
        .as_array_mut()
        .ok_or_else(|| Error::Invalid("invalid works inventory".into()))?;
    let mut by_id = BTreeMap::new();
    for work in works.drain(..) {
        let id = checked_text(&work["work"], 512)?.to_owned();
        ensure(by_id.insert(id, work).is_none(), "duplicate collected work")?;
    }
    Ok(by_id)
}

pub(super) fn reference(
    row: &Value,
    source: &str,
    url: &str,
    authors: &[Value],
    works: &BTreeMap<String, Value>,
) -> Result<Value> {
    let edition = &row["source"]["preprint"]["release"];
    let (title, date) = if row["source"]["kind"] == "preprint" {
        (&edition["title"], &edition["published_at"])
    } else {
        let work = works
            .get(s(&row["work"]))
            .ok_or_else(|| Error::Invalid("citation requires the collected work record".into()))?;
        ensure(
            work["current_version"] == row["version"]
                && work["source"]["sha256"] == row["archive_sha256"]
                && arr(&work["authors"])
                    .iter()
                    .map(|author| &author["name"])
                    .eq(authors.iter()),
            "citation work edition or authors differ from the frozen source",
        )?;
        (&work["title"], &work["published_on"])
    };
    let paper_title = checked_text(title, 2048)?;
    let names = authors.iter().map(s).collect::<Vec<_>>().join(", ");
    let citation = format!("{names}. {paper_title} (v{}).", row["version"]);
    ensure(
        citation.len() <= 2048,
        "reference citation exceeds receiver limit",
    )?;
    let locator = checked_text(&row["source"]["locator"], 4000)?;
    let revision = s(&row["source"]["revision"]);
    let path = s(&row["source"]["path"])
        .split('/')
        .map(urlpart)
        .collect::<Vec<_>>()
        .join("/");
    ensure(
        url.strip_prefix("https://github.com/mathesis-papers/")
            .and_then(|u| u.split_once("/blob/"))
            .is_some_and(|(repo, member)| {
                !repo.is_empty() && !repo.contains('/') && member == format!("{revision}/{path}")
            }),
        "citation URL must point to the original manuscript revision and member",
    )?;
    let (href, en, zh) = if locator.contains(": bytes ") {
        let spans = quote_spans(source.as_bytes(), locator)?;
        let lines = spans
            .into_iter()
            .map(|span| {
                let start = source.as_bytes()[..span.start]
                    .iter()
                    .filter(|b| **b == b'\n')
                    .count()
                    + 1;
                let end = start
                    + source.as_bytes()[span.start..span.end - 1]
                        .iter()
                        .filter(|b| **b == b'\n')
                        .count();
                (start, end)
            })
            .collect::<Vec<_>>();
        let (first, last) = lines[0];
        let positions = lines
            .iter()
            .map(|(a, b)| {
                if a == b {
                    a.to_string()
                } else {
                    format!("{a}–{b}")
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        (
            format!("{url}#L{first}-L{last}"),
            format!("Manuscript lines {positions}"),
            format!("原稿第 {positions} 行"),
        )
    } else {
        ensure(
            !locator.to_ascii_lowercase().contains("sha256")
                && !locator.to_ascii_lowercase().contains("sha-256"),
            "source locator requires a readable section or original line range",
        )?;
        (url.into(), locator.into(), locator.into())
    };
    ensure(
        en.len() <= 512 && zh.len() <= 512,
        "reference locator exceeds receiver limit",
    )?;
    let mut reference = json!({"citation":citation, "url":href, "locator":en, "translations":{"zh":{"locator":zh}}});
    if row["target"]["kind"] == "written-result" {
        reference["role"] = json!("written-proof");
    }
    if let Ok(timestamp) = chrono::DateTime::parse_from_rfc3339(s(date)) {
        reference["origin"] = json!({"proposers":[], "sourceYear":timestamp.year()});
    }
    Ok(reference)
}

pub(super) fn publication(
    row: &Value,
    source: &str,
    source_url: &str,
    authors: &[Value],
    value: Value,
    form: Value,
    works: &BTreeMap<String, Value>,
) -> Result<Vec<u8>> {
    let reading = &row["target"]["reading"];
    for lang in ["en", "zh"] {
        if target_template::formula_title(s(&reading[lang]["title"])) {
            return Err(Error::Invalid(format!(
                "reading.{lang}.title requires a plain-language description"
            )));
        }
    }
    let reference = reference(row, source, source_url, authors, works)?;
    let locator = &reference["locator"];
    let version = &row["version"];
    let content = json!({
        "title":reading["en"]["title"], "statement":reading["en"]["statement"],
        "statementSlug":slug(s(&reading["en"]["title"]), s(&row["identity"])),
        "source":format!("The cited manuscript, version {version}."),
        "translations":{"zh":{"title":reading["zh"]["title"],"statement":reading["zh"]["statement"],
            "source":format!("引文所列原稿，第 {version} 版。")}},
        "references":[reference], "tags":[form],
        "assumptions":checked_text(&row["template"]["fields"]["assumptions"],32768)?,
        "leanInputKind":"file", "leanStatement":row["target"]["lean"],
        "targetRegistration":{"kind":row["target"]["kind"],"authors":authors,
            "locator":locator,"priorCredit":checked_text(&reading["en"]["credit"],30000)?,"value":value}
    });
    let request = serde_json::to_vec(&content)?;
    ensure(
        request.len() <= MAX_REQUEST,
        "publication exceeds receiver body limit",
    )?;
    Ok(request)
}
