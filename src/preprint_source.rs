//! Additive public preprint adapter for the ordinary whole-source harness.
//! Author selection is independent of permanent archive/DOI consent.
use crate::{
    archive::preprints::{FileDescriptor, MediaDescriptor, ReleasePin},
    common::*,
    doi::Fetch,
    github::APP,
    source_members::Package,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

pub const SCHEMA: &str = "mathesis.preprint-preparation-input.v1";
pub const STATE_SCHEMA: &str = "mathesis.preprint-preparation-state.v1";
pub const MARKER: &str = "preprint-source-preparation-2026-12-09";
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    pub marker: String,
    pub time: String,
    pub release_sha256: String,
    pub package_sha256: String,
}
/// Byte ranges in source.md, checked before any model invocation. Core must
/// confirm manuscript completeness; the ordinary independent audit checks it.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Anchor {
    pub start: usize,
    pub end: usize,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PreparationInput {
    pub schema: String,
    pub kind: String,
    pub release: ReleasePin,
    pub source: FileDescriptor,
    pub manuscript: FileDescriptor,
    pub media: Vec<MediaDescriptor>,
    pub context: BTreeMap<String, Anchor>,
    pub selection: Selection,
}
/// Eligibility may be withdrawn while the already-public package stays frozen.
/// SDK snapshots retain `input` even when eligible=false; paid admission does not.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PreparationState {
    pub schema: String,
    pub input: PreparationInput,
    pub eligible: bool,
}
pub fn digest(value: &Value) -> String {
    sha(&serde_json::to_vec(&sorted(value)).expect("JSON"))
}
impl PreparationInput {
    pub fn package(&self) -> Value {
        json!({"schema":self.schema,"kind":self.kind,"release":self.release,"source":self.source,
            "manuscript":self.manuscript,"media":self.media,"context":self.context})
    }
}
fn uuid(value: &str) -> bool {
    matches(
        r"^[a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12}$",
        value,
    )
}
pub fn is_preprint(work: &Value) -> bool {
    work["preprint"].is_object()
}
fn file(file: &FileDescriptor, url: &str, license: &str) -> Result<()> {
    ensure(
        file.url == url
            && file.license == license
            && file.bytes > 0
            && file.bytes <= crate::source_members::ARCHIVE_LIMIT as u64
            && matches(r"^[a-f0-9]{64}$", &file.sha256),
        "preprint preparation file binding differs",
    )
}
pub fn validate(input: &PreparationInput, release: &Value) -> Result<()> {
    let pin = &input.release;
    let manifest = crate::archive::preprints::release_manifest(release);
    let license = s(&release["license"]);
    ensure(
        input.schema == SCHEMA
            && input.kind == "manuscript"
            && uuid(&pin.id)
            && uuid(&pin.paper)
            && pin.version > 0
            && release["id"] == pin.id
            && release["paper"] == pin.paper
            && release["version"] == pin.version
            && release["digest"] == pin.sha256
            && digest(&manifest) == pin.sha256
            && matches!(license, "CC-BY-4.0" | "CC0-1.0")
            && release["source_revision"].as_u64().is_some_and(|v| v > 0)
            && input.selection.marker == MARKER
            && input.selection.release_sha256 == pin.sha256
            && input.selection.package_sha256 == digest(&input.package()),
        "ineligible or changed preprint manuscript selection",
    )?;
    let published = chrono::DateTime::parse_from_rfc3339(s(&release["published_at"]))
        .map_err(|_| Error::Invalid("missing release publication time".into()))?;
    let rights = chrono::DateTime::parse_from_rfc3339(s(&release["rights_confirmed_at"]))
        .map_err(|_| Error::Invalid("missing release rights confirmation".into()))?;
    let selected = chrono::DateTime::parse_from_rfc3339(&input.selection.time)
        .map_err(|_| Error::Invalid("missing preparation selection time".into()))?;
    ensure(
        rights <= published && selected >= published,
        "preprint selection time differs",
    )?;
    let authors = release["authors"]
        .as_array()
        .filter(|a| !a.is_empty() && a.len() <= 128)
        .ok_or_else(|| Error::Invalid("preprint author binding missing".into()))?;
    ensure(
        authors.iter().all(|a| {
            a.as_str()
                .is_some_and(|s| !s.trim().is_empty() && s.len() <= 500)
        }) && !s(&release["title"]).trim().is_empty()
            && !s(&release["abstract_text"]).trim().is_empty()
            && !s(&release["statement"]).trim().is_empty(),
        "preprint manuscript context missing",
    )?;
    file(
        &input.source,
        &format!("/api/v1/preprints/{}/preparation/source", pin.id),
        license,
    )?;
    file(
        &input.manuscript,
        &format!("/api/v1/preprints/{}/source.md", pin.id),
        license,
    )?;
    let resources = release["resources"]
        .as_array()
        .filter(|r| r.len() <= 500)
        .ok_or_else(|| Error::Invalid("preprint selected resources missing".into()))?;
    let mut seen = BTreeSet::new();
    ensure(
        resources.iter().all(|r| {
            uuid(s(&r["id"]))
                && r["version"].as_u64().is_some_and(|v| v > 0)
                && seen.insert((s(&r["id"]), r["version"].to_string()))
                && matches!(s(&r["rights"]), "owned" | "permitted")
        }),
        "unauthorized or duplicate preprint resource",
    )?;
    ensure(
        input.media.len() == resources.iter().filter(|r| r["media"].is_object()).count(),
        "selected preprint media omitted or added",
    )?;
    let mut seen = BTreeSet::new();
    for media in &input.media {
        file(
            &media.file,
            &format!(
                "/api/v1/preprints/{}/resources/{}/{}/file",
                pin.id, media.resource, media.version
            ),
            license,
        )?;
        ensure(
            seen.insert((&media.resource, media.version))
                && resources.iter().any(|r| {
                    r["id"] == media.resource
                        && r["version"] == media.version
                        && r["media"]["blob"]["sha256"] == media.file.sha256
                        && r["media"]["blob"]["bytes"] == media.file.bytes
                }),
            "preprint media resource/version differs",
        )?;
    }
    let required = [
        "argument",
        "boundary_cases",
        "main_result",
        "question",
        "references",
    ];
    ensure(
        input.context.keys().map(String::as_str).eq(required),
        "complete manuscript context anchors required",
    )
}
pub fn work(release: &Value, input: &PreparationInput) -> Result<Value> {
    validate(input, release)?;
    let mut release = crate::archive::preprints::release_manifest(release);
    release.as_object_mut().unwrap().remove("schema");
    release["id"] = json!(input.release.id);
    release["digest"] = json!(input.release.sha256);
    Ok(
        json!({"work":input.release.id,"record":null,"publication":"public","current_version":input.release.version,
        "title":release["title"],"authors":arr(&release["authors"]).iter().map(|name|json!({"name":name})).collect::<Vec<_>>(),
        "license":release["license"],"source":input.source,"repository_url":format!("https://github.com/mathesis-papers/paper-{}",input.release.paper),
        "preprint":{"release":release,"preparation":input}}),
    )
}
pub fn binding(work: &Value) -> Result<PreparationInput> {
    let input: PreparationInput = serde_json::from_value(work["preprint"]["preparation"].clone())?;
    let expected = self::work(&work["preprint"]["release"], &input)?;
    ensure(
        expected
            .as_object()
            .unwrap()
            .iter()
            .all(|(k, v)| work[k] == *v),
        "preprint work mapping differs",
    )?;
    ensure(
        object(work)?
            .keys()
            .all(|key| expected.get(key).is_some() || key == "repository_name")
            && work
                .get("repository_name")
                .is_none_or(|name| *name == format!("paper-{}", input.release.paper)),
        "unexpected preprint work metadata",
    )?;
    Ok(input)
}
/// Shared prepared-feed/source-package gate. This checks the original binding
/// without requiring a source still to be current (late results keep this pin).
pub fn validate_prepared(row: &Value) -> Result<()> {
    let source = &row["source"];
    if source["kind"] != "preprint" {
        return ensure(
            source.get("preprint").is_none(),
            "preprint binding on another source kind",
        );
    }
    let input: PreparationInput =
        serde_json::from_value(source["preprint"]["preparation"].clone())?;
    let work = self::work(&source["preprint"]["release"], &input)?;
    let origin = format!("mathesis-papers/paper-{}", input.release.paper);
    let relative = s(&source["path"])
        .strip_prefix(&format!("preprints/v{}/manuscript/", input.release.version))
        .ok_or_else(|| Error::Invalid("prepared preprint member/version differs".into()))?;
    let descriptor = if relative == "source.md" {
        &input.manuscript
    } else {
        &input
            .media
            .iter()
            .find(|m| relative == format!("media/{}-{}", m.resource, m.version))
            .ok_or_else(|| Error::Invalid("unselected prepared preprint member".into()))?
            .file
    };
    let path = s(&source["path"])
        .split('/')
        .map(urlpart)
        .collect::<Vec<_>>()
        .join("/");
    ensure(
        row["work"] == input.release.id
            && source["reading"].is_null()
            && source["preprint"] == work["preprint"]
            && row["version"] == input.release.version
            && row["archive_sha256"] == input.source.sha256
            && source["authors"] == work["preprint"]["release"]["authors"]
            && source["sha256"] == descriptor.sha256
            && source["bytes"] == descriptor.bytes
            && row["repository"]["origin"] == origin
            && matches(
                r"^mathesis-papers/[A-Za-z0-9_.-]{1,100}$",
                s(&row["repository"]["current"]),
            )
            && row["repository"]["id"].as_u64().is_some_and(|id| id > 0)
            && row["identity"] == format!("{origin}/{}", s(&row["target"]["id"]))
            && source["url"]
                == format!(
                    "https://github.com/{}/blob/{}/{path}",
                    s(&row["repository"]["current"]),
                    s(&source["revision"])
                ),
        "prepared preprint source/release/resource/author identity differs",
    )?;
    full_sha(s(&source["revision"]))
}
/// Parse only a release-selected ZIP; raw Markdown is never implicitly eligible.
pub fn package(work: &Value, bytes: &[u8]) -> Result<Package> {
    let input = binding(work)?;
    ensure(
        sha(bytes) == input.source.sha256
            && bytes.len() as u64 == input.source.bytes
            && bytes.starts_with(b"PK"),
        "preprint source ZIP changed",
    )?;
    let package = crate::source_members::parse(bytes)?;
    let mut expected = BTreeMap::from([("source.md".to_owned(), &input.manuscript)]);
    for media in &input.media {
        expected.insert(
            format!("media/{}-{}", media.resource, media.version),
            &media.file,
        );
    }
    ensure(
        package.members.len() == expected.len()
            && expected.iter().all(|(path, f)| {
                package
                    .members
                    .get(path)
                    .is_some_and(|b| sha(b) == f.sha256 && b.len() as u64 == f.bytes)
            }),
        "preprint ZIP adds, omits or changes selected bytes",
    )?;
    let text = std::str::from_utf8(&package.members["source.md"])
        .map_err(|_| Error::Invalid("manuscript is not UTF-8".into()))?;
    ensure(
        text.len() >= 256 && text.lines().filter(|l| !l.trim().is_empty()).count() >= 8,
        "one-line notes lack complete manuscript context",
    )?;
    let mut ranges = Vec::new();
    for anchor in input.context.values() {
        ensure(
            anchor.end > anchor.start
                && anchor.end - anchor.start >= 16
                && text
                    .get(anchor.start..anchor.end)
                    .is_some_and(|t| !t.trim().is_empty())
                && ranges
                    .iter()
                    .all(|(start, end)| anchor.end <= *start || anchor.start >= *end),
            "invalid, overlapping or empty manuscript context",
        )?;
        ranges.push((anchor.start, anchor.end));
    }
    Ok(package)
}
pub fn current(work: &Value, fetch: &dyn Fetch) -> Result<bool> {
    let input = binding(work)?;
    let base = format!("{APP}/api/v1/preprints/{}", input.release.id);
    let live: Value = serde_json::from_slice(&fetch.fetch(&base, 8 * 1024 * 1024)?)?;
    let selection: Option<PreparationState> =
        serde_json::from_slice(&fetch.fetch(&format!("{base}/preparation"), 2 * 1024 * 1024)?)?;
    let Some(selection) = selection else {
        return Ok(false);
    };
    if self::work(&live, &input)?["preprint"]["release"] != work["preprint"]["release"]
        || selection.schema != STATE_SCHEMA
        || !selection.eligible
        || selection.input != input
    {
        return Ok(false);
    }
    validate(&input, &live)?;
    let bytes = fetch.fetch(
        &format!("{APP}{}", input.source.url),
        crate::source_members::ARCHIVE_LIMIT,
    )?;
    let package = package(work, &bytes)?;
    // Rejoin the original public files too; a stale generated ZIP is no fallback.
    for (path, file) in std::iter::once(("source.md".to_owned(), &input.manuscript)).chain(
        input
            .media
            .iter()
            .map(|m| (format!("media/{}-{}", m.resource, m.version), &m.file)),
    ) {
        if fetch.fetch(
            &format!("{APP}{}", file.url),
            crate::whole_paper::SOURCE_LIMIT,
        )? != package.members[&path]
        {
            return Ok(false);
        }
    }
    Ok(true)
}
pub(crate) fn staged(stage: &Path) -> Result<Vec<Value>> {
    let root = stage.join("preprints");
    if !root.exists() {
        return Ok(vec![]);
    }
    let index = read(&root.join("index.json"))?;
    ensure(
        index["schema"] == "mathesis.preprint-repositories.v1",
        "invalid preprint publication stage",
    )?;
    let mut rows = Vec::new();
    for repo in arr(&index["repositories"]) {
        let name = s(&repo["repository"]);
        ensure(
            name == format!("paper-{}", s(&repo["paper"])) && uuid(s(&repo["paper"])),
            "preprint repository mapping differs",
        )?;
        for release in arr(&repo["releases"]) {
            let version = release["version"]
                .as_u64()
                .filter(|v| *v > 0)
                .ok_or_else(|| Error::Invalid("missing preprint version".into()))?;
            let dir = root.join(name).join(format!("preprints/v{version}"));
            let path = dir.join("preparation.json");
            if !path.is_file() {
                continue;
            } // Old SDKs/publications stay usable.
            let saved = read(&path)?;
            let input: PreparationInput = serde_json::from_value(saved["preparation"].clone())?;
            let mut row = work(&saved["release"], &input)?;
            let manifest = read(&dir.join("manifest.json"))?;
            ensure(
                release["id"] == input.release.id
                    && release["sha256"] == input.release.sha256
                    && version == input.release.version
                    && repo["paper"] == input.release.paper
                    && manifest["sha256"] == input.release.sha256
                    && manifest["manifest"]
                        == crate::archive::preprints::release_manifest(&saved["release"]),
                "staged preprint release differs",
            )?;
            let package = package(
                &row,
                &read_cap(
                    &dir.join("source.archive"),
                    crate::source_members::ARCHIVE_LIMIT,
                )?,
            )?;
            for (path, bytes) in package.members {
                ensure(
                    read_cap(
                        &dir.join("manuscript").join(path),
                        crate::whole_paper::SOURCE_LIMIT,
                    )? == bytes,
                    "staged preprint manuscript member differs",
                )?;
            }
            row["repository_name"] = json!(name);
            rows.push(row);
        }
    }
    Ok(rows)
}
/// Frozen publication bytes, from the same author repository and Git revision.
pub(crate) fn published(repo: &Path, revision: &str, work: &Value) -> Result<(Vec<u8>, Vec<u8>)> {
    let input = binding(work)?;
    let prefix = format!("preprints/v{}", input.release.version);
    let saved: Value = serde_json::from_slice(&crate::whole_paper::blob(
        repo,
        revision,
        &format!("{prefix}/preparation.json"),
        crate::whole_paper::SOURCE_LIMIT,
    )?)?;
    ensure(
        saved == work["preprint"],
        "Git preprint release/selection differs",
    )?;
    let manifest: Value = serde_json::from_slice(&crate::whole_paper::blob(
        repo,
        revision,
        &format!("{prefix}/manifest.json"),
        crate::whole_paper::SOURCE_LIMIT,
    )?)?;
    ensure(
        manifest["sha256"] == input.release.sha256
            && manifest["manifest"]
                == crate::archive::preprints::release_manifest(&saved["release"]),
        "Git preprint manifest differs",
    )?;
    let bytes = crate::whole_paper::blob(
        repo,
        revision,
        &format!("{prefix}/source.archive"),
        crate::source_members::ARCHIVE_LIMIT,
    )?;
    package(work, &bytes)?;
    Ok((
        packed(&json!({"schema":"mathesis.preprint-source-record.v1","work":work})),
        bytes,
    ))
}

#[cfg(test)]
mod tests;
