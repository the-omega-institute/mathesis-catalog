use super::*;
use crate::paper_pipeline::whole::publication::bank::quote_spans;
use chrono::Datelike;

pub(super) fn titles(root: &Path) -> Result<BTreeMap<String, Value>> {
    let path = root.join("lean4human-editorial-titles.json");
    let document: Value = if path.try_exists()? {
        serde_json::from_slice(&read_cap(&path, 4 * 1024 * 1024)?)?
    } else {
        json!({"schema":"mathesis.lean4human-editorial-titles.v1","entries":[]})
    };
    ensure(
        document["schema"] == "mathesis.lean4human-editorial-titles.v1",
        "invalid editorial title schema",
    )?;
    let mut titles = BTreeMap::new();
    let entries = document["entries"]
        .as_array()
        .filter(|entries| entries.len() <= 10000)
        .ok_or_else(|| Error::Invalid("invalid editorial title entries".into()))?;
    for entry in entries {
        let identity = checked_text(&entry["identity"], 2048)?;
        hash(&entry["source_sha256"])?;
        hash(&entry["target_sha256"])?;
        for locale in ["en", "zh"] {
            checked_text(&entry["original"][locale], 320)?;
            let title = checked_text(&entry["replacement"][locale], 320)?;
            ensure(
                !target_template::formula_title(title),
                "editorial replacement still contains a formula",
            )?;
        }
        ensure(
            titles.insert(identity.into(), entry.clone()).is_none(),
            "duplicate editorial title identity",
        )?;
    }
    for (identity, text) in texts(root)? {
        titles.entry(identity).or_insert_with(|| json!({}))["text"] = text;
    }
    Ok(titles)
}

/// Reviewed plain-language replacements for the registered mathematical value
/// and prior credit. The receiver accepts formulas only in the statement and
/// the assumptions, so curated value and credit text that cites a formula needs
/// a plain-language reading before it can be published.
fn texts(root: &Path) -> Result<BTreeMap<String, Value>> {
    let path = root.join("lean4human-editorial-text.json");
    if !path.try_exists()? {
        return Ok(BTreeMap::new());
    }
    let bytes = read_cap(&path, 16 * 1024 * 1024)?;
    let document: Value = serde_json::from_slice(&bytes)?;
    ensure(
        document["schema"] == "mathesis.lean4human-editorial-text.v1",
        "invalid editorial text schema",
    )?;
    let mut texts = BTreeMap::new();
    let entries = document["entries"]
        .as_array()
        .filter(|entries| entries.len() <= 10000)
        .ok_or_else(|| Error::Invalid("invalid editorial text entries".into()))?;
    for entry in entries {
        let identity = checked_text(&entry["identity"], 2048)?;
        hash(&entry["source_sha256"])?;
        hash(&entry["target_sha256"])?;
        let mut fields = 0;
        for field in ["value", "credit"] {
            let replacement = &entry[field];
            if replacement.is_null() {
                continue;
            }
            fields += 1;
            hash(&replacement["original_sha256"])?;
            for locale in ["en", "zh"] {
                let text = checked_text(&replacement[locale], 30000)?;
                ensure(
                    !super::plain_text::contains_formula(text),
                    "editorial replacement still contains a formula",
                )?;
                // The source review states motivation and contribution
                // separately: a value is those two paragraphs, in that order.
                ensure(
                    field != "value" || paragraphs(text).is_some(),
                    "editorial value needs a motivation and a contribution paragraph",
                )?;
            }
        }
        if let Some(citation) = entry.get("citation") {
            fields += 1;
            ensure(
                object(citation)?.len() == 2,
                "citation reading accepts only original_sha256 and replacement",
            )?;
            hash(&citation["original_sha256"])?;
            let replacement = checked_text(&citation["replacement"], 2048)?;
            ensure(
                !super::plain_text::contains_formula(replacement),
                "editorial citation still contains a formula",
            )?;
        }
        if let Some(review) = entry.get("review") {
            fields += 1;
            hash(&review["original_sha256"])?;
            let replacement = &review["replacement"];
            ensure(
                object(replacement)?.len() == 2,
                "review reading requires both locales",
            )?;
            for locale in ["en", "zh"] {
                ensure(
                    object(&replacement[locale])?.len() == 3,
                    "review reading accepts only motivation, contribution and credit",
                )?;
                for field in ["motivation", "contribution", "credit"] {
                    let text = checked_text(&replacement[locale][field], 30000)?;
                    ensure(
                        text.len() >= 20 && !super::plain_text::contains_formula(text),
                        "review reading requires sufficient plain-language text",
                    )?;
                }
            }
        }
        ensure(fields > 0, "editorial text entry replaces no field")?;
        ensure(
            texts.insert(identity.to_owned(), entry.clone()).is_none(),
            "duplicate editorial text identity",
        )?;
    }
    Ok(texts)
}

/// The motivation and contribution paragraphs of a registered value.
pub(super) fn paragraphs(value: &str) -> Option<(&str, &str)> {
    let (motivation, contribution) = value.split_once("\n\n")?;
    (!motivation.trim().is_empty() && !contribution.trim().is_empty())
        .then_some((motivation, contribution))
}

/// The reviewed replacement text of one original, for its source review. The
/// review states a replacement only where the saved publication request of
/// that original carries exactly that replacement.
pub(super) fn review_text(root: &Path, identity: &str) -> Result<Option<Value>> {
    Ok(texts(root)?.remove(identity))
}

// This explicit display-only mapping supports historical publications whose
// frozen value predates the receiver's plain-text rule. Its complete old reading
// and original source/Target must match; publication requests stay immutable.
pub(super) fn review_reading(
    packet: &Value,
    original: &Value,
    text: Option<&Value>,
) -> Result<Value> {
    let Some(entry) = text.filter(|entry| entry.get("review").is_some()) else {
        return Ok(original.clone());
    };
    // The frozen source URL contains the original repository; do not select a
    // current inventory row, whose display or source version may have advanced.
    let source_repository = s(&packet["source"]["url"])
        .strip_prefix("https://github.com/")
        .and_then(|url| url.split_once("/blob/"))
        .map(|(repository, _)| repository)
        .ok_or_else(|| {
            Error::Invalid("review reading requires original source repository".into())
        })?;
    let identity = format!(
        "{source_repository}/{}",
        s(&packet["curation"]["entry"]["id"])
    );
    ensure(
        entry["identity"] == identity
            && entry["source_sha256"] == packet["source"]["sha256"]
            && entry["target_sha256"] == packet["context"]["targetDigest"]
            && entry["review"]["original_sha256"] == digest(original),
        "review reading no longer matches original identity, source, Target or reading",
    )?;
    Ok(entry["review"]["replacement"].clone())
}

/// The digest an editorial text entry pins: the exact curated strings it replaces.
pub(super) fn text_pin(originals: &[&str]) -> String {
    sha(originals.join("\0").as_bytes())
}

/// The registered value and prior credit to publish: the curated reading, or
/// its reviewed plain-language replacement while that still matches the reading.
fn display_text(
    row: &Value,
    mut value: Value,
    overrides: &BTreeMap<String, Value>,
) -> Result<(Value, String)> {
    let reading = &row["target"]["reading"];
    let mut credit = checked_text(&reading["en"]["credit"], 30000)?.to_owned();
    let mut credit_zh = s(&reading["zh"]["credit"]);
    let entry = match overrides.get(s(&row["identity"])) {
        Some(entry) if !entry["text"].is_null() => &entry["text"],
        _ => return review_credit(value, credit, credit_zh),
    };
    ensure(
        entry["source_sha256"] == row["source"]["sha256"]
            && entry["target_sha256"] == row["target"]["sha256"]
            && (entry["value"].is_null()
                || entry["value"]["original_sha256"]
                    == text_pin(&[s(&value["en"]), s(&value["zh"])]))
            && (entry["credit"].is_null()
                || entry["credit"]["original_sha256"] == text_pin(&[&credit, credit_zh])),
        "editorial text no longer matches the original source, target or reading",
    )?;
    if !entry["value"].is_null() {
        value = json!({"en":entry["value"]["en"],"zh":entry["value"]["zh"]});
    }
    if let Some(replacement) = entry["credit"]["en"].as_str() {
        credit = replacement.to_owned();
        credit_zh = s(&entry["credit"]["zh"]);
    }
    review_credit(value, credit, credit_zh)
}

/// The publication carries the English credit only. The source review of the
/// same original states the Chinese credit as plain text, and the receiver
/// refuses a formula there, so that credit is checked before publication.
fn review_credit(value: Value, credit: String, credit_zh: &str) -> Result<(Value, String)> {
    if super::plain_text::contains_formula(credit_zh) {
        return Err(Error::Invalid(
            "/review/reading/zh/credit requires plain language (receiver rule formula_in_plain_text)"
                .into(),
        ));
    }
    Ok((value, credit))
}

fn display_titles(row: &Value, overrides: &BTreeMap<String, Value>) -> Result<Value> {
    let reading = &row["target"]["reading"];
    if let Some(entry) = overrides
        .get(s(&row["identity"]))
        .filter(|entry| !entry["replacement"].is_null())
    {
        ensure(
            entry["source_sha256"] == row["source"]["sha256"]
                && entry["target_sha256"] == row["target"]["sha256"]
                && ["en", "zh"]
                    .into_iter()
                    .all(|locale| entry["original"][locale] == reading[locale]["title"]),
            "editorial title no longer matches the original source, target or reading",
        )?;
        return Ok(entry["replacement"].clone());
    }
    Ok(json!({"en":reading["en"]["title"],"zh":reading["zh"]["title"]}))
}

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

/// A reviewed rendering of the complete citation, bound to the exact source,
/// Target and generated bibliography. The work record and reference location
/// remain authoritative; a later pass selects saved original request bytes.
fn display_citation(
    row: &Value,
    reference: &mut Value,
    overrides: &BTreeMap<String, Value>,
) -> Result<()> {
    let Some(entry) = overrides
        .get(s(&row["identity"]))
        .map(|entry| &entry["text"])
        .filter(|entry| entry.get("citation").is_some())
    else {
        return Ok(());
    };
    ensure(
        entry["source_sha256"] == row["source"]["sha256"]
            && entry["target_sha256"] == row["target"]["sha256"]
            && entry["citation"]["original_sha256"] == text_pin(&[s(&reference["citation"])]),
        "editorial citation no longer matches the original source, target or bibliography",
    )?;
    reference["citation"] = entry["citation"]["replacement"].clone();
    Ok(())
}

pub(super) fn publication(
    row: &Value,
    source: &str,
    source_url: &str,
    authors: &[Value],
    value: Value,
    form: Value,
    works: &BTreeMap<String, Value>,
    overrides: &BTreeMap<String, Value>,
) -> Result<Vec<u8>> {
    let reading = &row["target"]["reading"];
    let titles = display_titles(row, overrides)?;
    for lang in ["en", "zh"] {
        if target_template::formula_title(s(&titles[lang])) {
            return Err(Error::Invalid(format!(
                "reading.{lang}.title requires a plain-language description"
            )));
        }
    }
    let (value, credit) = display_text(row, value, overrides)?;
    let mut reference = reference(row, source, source_url, authors, works)?;
    display_citation(row, &mut reference, overrides)?;
    let locator = &reference["locator"];
    let version = &row["version"];
    let content = json!({
        "title":titles["en"], "statement":reading["en"]["statement"],
        "statementSlug":slug(s(&titles["en"]), s(&row["identity"])),
        "source":format!("The cited manuscript, version {version}."),
        "translations":{"zh":{"title":titles["zh"],"statement":reading["zh"]["statement"],
            "source":format!("引文所列原稿，第 {version} 版。")}},
        "references":[reference], "tags":[form],
        "assumptions":checked_text(&row["template"]["fields"]["assumptions"],32768)?,
        "leanInputKind":"file", "leanStatement":row["target"]["lean"],
        "targetRegistration":{"kind":row["target"]["kind"],"authors":authors,
            "locator":locator,"priorCredit":credit,"value":value}
    });
    if let Some(path) = super::plain_text::formula_field(&content) {
        return Err(Error::Invalid(format!(
            "{path} requires plain language (receiver rule formula_in_plain_text)"
        )));
    }
    let request = serde_json::to_vec(&content)?;
    ensure(
        request.len() <= MAX_REQUEST,
        "publication exceeds receiver body limit",
    )?;
    Ok(request)
}
