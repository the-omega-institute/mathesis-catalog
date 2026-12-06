//! Pinned, bounded library-source searches. These receipts discover candidates;
//! they never establish entailment, novelty, proof verification or credit.
use crate::common::*;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Library {
    pub name: String,
    pub root: PathBuf,
    pub repository: String,
    pub revision: String,
    pub source_url: String,
    pub license: String,
}

pub fn libraries(path: &Path) -> Result<Vec<Library>> {
    let found: Vec<Library> = serde_json::from_slice(&fs::read(path)?)?;
    ensure(
        !found.is_empty() && found.len() <= 4,
        "knowledge scan needs 1–4 sources",
    )?;
    let mut names = BTreeSet::new();
    for source in &found {
        ensure(
            names.insert(source.name.clone())
                && matches(r"^[a-z0-9-]{1,80}$", &source.name)
                && matches(r"^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$", &source.repository)
                && matches(r"^[a-f0-9]{40}$", &source.revision)
                && source.source_url.starts_with("https://")
                && !source.license.trim().is_empty()
                && source.license.chars().count() <= 500
                && !source.license.chars().any(char::is_control),
            "invalid or duplicate knowledge source pin",
        )?;
        let output = Command::new("git")
            .arg("-C")
            .arg(&source.root)
            .args(["cat-file", "-t", &source.revision])
            .output()?;
        ensure(
            output.status.success() && output.stdout == b"commit\n",
            "knowledge source commit unavailable",
        )?;
    }
    Ok(found)
}

fn terms(entry: &Value) -> Vec<String> {
    let supplied: Vec<_> = arr(&entry["search_terms"])
        .iter()
        .filter_map(Value::as_str)
        .filter(|s| (3..=100).contains(&s.len()) && !s.chars().any(char::is_control))
        .map(str::to_owned)
        .take(8)
        .collect();
    if !supplied.is_empty() {
        return supplied;
    }
    let title = entry["reading"]["en"]["title"]
        .as_str()
        .or(entry["title"].as_str())
        .unwrap_or("");
    let stop = [
        "theorem",
        "lemma",
        "every",
        "with",
        "from",
        "that",
        "this",
        "when",
        "case",
        "bound",
        "formula",
        "result",
        "conjecture",
    ];
    title
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|s| s.len() >= 4 && !stop.contains(&s.to_ascii_lowercase().as_str()))
        .map(str::to_owned)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .take(8)
        .collect()
}

pub fn search(entry: &Value, sources: &[Library]) -> Result<Value> {
    let query = terms(entry);
    let mut readings = Vec::new();
    for source in sources {
        let mut omitted = Vec::new();
        let mut hits = Vec::new();
        let mut names = Vec::new();
        if !query.is_empty() {
            let mut command = Command::new("git");
            command.arg("-C").arg(&source.root).args([
                "grep",
                "-l",
                "-z",
                "-I",
                "-i",
                "-F",
                "--no-textconv",
            ]);
            for term in &query {
                command.arg("-e").arg(term);
            }
            let output = command
                .arg(&source.revision)
                .args(["--", "*.lean"])
                .output()?;
            ensure(
                output.status.success() || output.status.code() == Some(1),
                "knowledge source search failed",
            )?;
            ensure(
                output.stdout.len() <= 4 * 1024 * 1024,
                "knowledge path inventory exceeds bound",
            )?;
            let prefix = format!("{}:", source.revision);
            for line in std::str::from_utf8(&output.stdout)
                .map_err(|_| Error::Invalid("knowledge paths are not UTF-8".into()))?
                .split('\0')
                .filter(|s| !s.is_empty())
            {
                names.push(
                    line.strip_prefix(&prefix)
                        .ok_or_else(|| Error::Invalid("knowledge path lost its pin".into()))?
                        .to_owned(),
                );
            }
        }
        for path in names.iter().take(6) {
            safe_path(path)?;
            let object = format!("{}:{path}", source.revision);
            let output = Command::new("git")
                .arg("-C")
                .arg(&source.root)
                .args(["show", &object])
                .output()?;
            ensure(output.status.success(), "knowledge blob unavailable")?;
            if output.stdout.len() > 2 * 1024 * 1024 {
                omitted.push(format!("{path}: source exceeds 2 MiB"));
                continue;
            }
            let bytes = output.stdout;
            let text = std::str::from_utf8(&bytes)
                .map_err(|_| Error::Invalid("Lean source is not UTF-8".into()))?;
            let lower = text.to_ascii_lowercase();
            let first = query
                .iter()
                .filter_map(|t| lower.find(&t.to_ascii_lowercase()))
                .min()
                .unwrap_or(0);
            let mut start = first.saturating_sub(600);
            while !text.is_char_boundary(start) {
                start -= 1;
            }
            let mut end = (start + 8000).min(text.len());
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            let excerpt = &text[start..end];
            hits.push(json!({"path":path,"source_sha256":sha(&bytes),"source_bytes":bytes.len(),
                "excerpt_sha256":sha(excerpt.as_bytes()),"excerpt_start":start,
                "excerpt_truncated":excerpt.len()<bytes.len(),"excerpt":excerpt,
                "url":format!("https://github.com/{}/blob/{}/{path}",source.repository,source.revision)}));
        }
        readings.push(json!({"library":source.name,"repository":source.repository,"revision":source.revision,
            "source_url":source.source_url,"license":source.license,"query_terms":query,
            "matched_modules":names.len(),"returned_modules":hits,"omitted_modules":names.len().saturating_sub(6),
            "omissions":omitted,"scope":"case-insensitive fixed-string search of Lean source at this exact Git commit; bounded source windows only"}));
    }
    Ok(
        json!({"schema":"mathesis.preparation-knowledge-search.v1","target_sha256":entry["target_sha256"],
        "coverage":"unassessed","limits":"Candidate discovery only. A match is not entailment; no match is not global novelty. No Lean proof was replayed.",
        "sources":readings}),
    )
}

/// Exact target/query/source intents are reused on retry, including interrupted
/// batches. Original response bytes precede index publication and consumption.
pub fn scan(catalog: &Path, config: &Path) -> Result<Value> {
    let sources = libraries(config)?;
    let mut index = BTreeMap::new();
    fs::create_dir_all(catalog.join("knowledge-searches"))?;
    for bank in super::whole::publication::bank::load(catalog)? {
        for entry in arr(&bank["entries"]) {
            let pins: Vec<_> = sources
                .iter()
                .map(|s| {
                    json!({"name":s.name,"repository":s.repository,
                "revision":s.revision,"source_url":s.source_url,"license":s.license})
                })
                .collect();
            let intent = json!({"schema":"mathesis.preparation-knowledge-search-intent.v1",
                "target_sha256":entry["target_sha256"],"terms":terms(entry),"sources":pins});
            let key = sha(&packed(&intent));
            let path = format!("knowledge-searches/{key}.json");
            let full = catalog.join(&path);
            if !full.is_file() {
                atomic(
                    &catalog.join(format!("knowledge-searches/{key}.intent.json")),
                    &packed(&intent),
                )?;
                let mut receipt = search(entry, &sources)?;
                receipt["intent"] = intent.clone();
                receipt["checked_at"] = json!(now());
                atomic(&full, &packed(&receipt))?;
            }
            let bytes = fs::read(&full)?;
            let receipt: Value = serde_json::from_slice(&bytes)?;
            ensure(
                receipt["intent"] == intent,
                "saved knowledge search intent differs",
            )?;
            let identity = format!("{}/{}", s(&bank["work"]), s(&entry["id"]));
            index.insert(
                identity,
                json!({"work":bank["work"],"version":bank["version"],
                "target_sha256":entry["target_sha256"],"path":path,"sha256":sha(&bytes)}),
            );
        }
    }
    let result = json!({"schema":"mathesis.preparation-knowledge-search-index.v1","entries":index});
    atomic(
        &catalog.join("knowledge-searches-index.json"),
        &packed(&result),
    )?;
    Ok(
        json!({"searched":index.len(),"coverage":"unassessed","index":"knowledge-searches-index.json"}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn git(root: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .arg("-C")
            .arg(root)
            .args([
                "-c",
                "user.name=fixture",
                "-c",
                "user.email=fixture@invalid",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().trim().into()
    }
    #[test]
    fn searches_bind_exact_commits_and_retry_reuses_original_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        git(root, &["init", "-q"]);
        fs::write(
            root.join("Number.lean"),
            "-- synthetic source\ntheorem plus_zero (n : Nat) : n + 0 = n := Nat.add_zero n\n",
        )
        .unwrap();
        git(root, &["add", "Number.lean"]);
        git(root, &["commit", "-qm", "source"]);
        let revision = git(root, &["rev-parse", "HEAD"]);
        let source = Library {
            name: "fixture".into(),
            root: root.into(),
            repository: "fixture/library".into(),
            revision,
            source_url: "https://github.com/fixture/library".into(),
            license: "Apache-2.0".into(),
        };
        fs::write(
            root.join("Number.lean"),
            "-- dirty worktree must not become source evidence",
        )
        .unwrap();
        let target =
            json!({"id":"target","search_terms":["plus_zero"],"target_sha256":"a".repeat(64)});
        let result = search(&target, std::slice::from_ref(&source)).unwrap();
        assert_eq!(result["coverage"], "unassessed");
        assert!(s(&result["sources"][0]["returned_modules"][0]["excerpt"])
            .contains("theorem plus_zero"));
        fs::create_dir(root.join("prepared-batch")).unwrap();
        atomic(
            &root.join("prepared-batch/work.json"),
            &packed(&json!({"schema":"mathesis.direct-prepared-batch.v1",
            "work":"work","version":1,"entries":[target]})),
        )
        .unwrap();
        let config = root.join("sources.json");
        atomic(
            &config,
            &packed(
                &json!([{"name":source.name,"root":source.root,"repository":source.repository,
            "revision":source.revision,"source_url":source.source_url,"license":source.license}]),
            ),
        )
        .unwrap();
        assert_eq!(scan(root, &config).unwrap()["searched"], 1);
        let first = fs::read(root.join("knowledge-searches-index.json")).unwrap();
        scan(root, &config).unwrap();
        assert_eq!(
            first,
            fs::read(root.join("knowledge-searches-index.json")).unwrap()
        );
    }
}
