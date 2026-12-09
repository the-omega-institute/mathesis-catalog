//! Independent author-consented preprints. No accepted-WP or private API inputs.
//! This producer shares the original registry mutation/recovery engine and ledger.
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const KIND: &str = "mathesis.preprint-archive.v1";
pub const INPUT: &str = "mathesis.preprint-archive-input.v1";
pub const CONSENT: &str = "preprint-permanent-archive-2026-12-09";

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ReleasePin {
    pub id: String,
    pub paper: String,
    pub version: u64,
    pub sha256: String,
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct FileDescriptor {
    pub url: String,
    pub sha256: String,
    pub bytes: u64,
    pub license: String,
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct MediaDescriptor {
    pub resource: String,
    pub version: u32,
    pub file: FileDescriptor,
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ArchiveConsent {
    pub marker: String,
    pub time: String,
    pub release_sha256: String,
    pub package_sha256: String,
}
/// GET /api/v1/preprints/{release}/archive. Null/404 means not eligible.
/// Consent is separate from publication rights. Citation fields are additive
/// readbacks and are excluded from the immutable package/consent digest.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ArchiveInput {
    pub schema: String,
    pub kind: String,
    pub release: ReleasePin,
    pub manuscript: FileDescriptor,
    pub media: Vec<MediaDescriptor>,
    pub consent: ArchiveConsent,
    #[serde(default)]
    pub doi: Option<String>,
    #[serde(default)]
    pub concept_doi: Option<String>,
}
impl ArchiveInput {
    pub fn package(&self) -> Value {
        json!({"schema":INPUT,"kind":self.kind,"release":self.release,
            "manuscript":self.manuscript,"media":self.media})
    }
}
fn uuid(id: &str) -> bool {
    matches(
        r"^[a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12}$",
        id,
    )
}
pub(crate) fn release_manifest(release: &Value) -> Value {
    let mut manifest = json!({"schema":"mathesis.preprint.v1"});
    for key in [
        "paper",
        "version",
        "title",
        "authors",
        "abstract_text",
        "statement",
        "resources",
        "license",
        "published_at",
        "source_revision",
        "rights_confirmed_at",
    ] {
        manifest[key] = release[key].clone();
    }
    manifest
}
fn file(file: &FileDescriptor, url: &str, license: &str) -> Result<()> {
    ensure(
        file.url == url
            && file.license == license
            && file.bytes > 0
            && file.bytes <= FILE_CAP as u64
            && matches(r"^[a-f0-9]{64}$", &file.sha256),
        "preprint archive file route, rights or bounds differ",
    )
}
fn validate(input: &ArchiveInput, release: &Value) -> Result<Value> {
    let pin = &input.release;
    let manifest = release_manifest(release);
    ensure(
        input.schema == INPUT
            && input.kind == "manuscript"
            && uuid(&pin.id)
            && uuid(&pin.paper)
            && pin.version > 0
            && release["id"] == pin.id
            && release["paper"] == pin.paper
            && release["version"] == pin.version
            && release["digest"] == pin.sha256
            && compact_digest(&manifest) == pin.sha256
            && input.consent.marker == CONSENT
            && input.consent.release_sha256 == pin.sha256
            && input.consent.package_sha256 == compact_digest(&input.package())
            && nonempty(&release["title"], 4000)
            && nonempty(&release["abstract_text"], 100_000)
            && nonempty(&release["statement"], 512 * 1024)
            && release["source_revision"].as_u64().is_some_and(|v| v > 0),
        "preprint is not an exact consented manuscript release",
    )?;
    let published = chrono::DateTime::parse_from_rfc3339(s(&release["published_at"]))
        .map_err(|_| Error::Invalid("preprint publication time missing".into()))?;
    let consent = chrono::DateTime::parse_from_rfc3339(&input.consent.time)
        .map_err(|_| Error::Invalid("permanent archive consent time missing".into()))?;
    let rights = chrono::DateTime::parse_from_rfc3339(s(&release["rights_confirmed_at"]))
        .map_err(|_| Error::Invalid("preprint rights confirmation missing".into()))?;
    ensure(
        consent >= published && rights <= published,
        "preprint consent predates its release",
    )?;
    let license = s(&release["license"]);
    ensure(
        matches!(license, "CC-BY-4.0" | "CC0-1.0"),
        "unsupported preprint archive license",
    )?;
    let authors = release["authors"]
        .as_array()
        .filter(|a| !a.is_empty() && a.len() <= 128)
        .ok_or_else(|| Error::Invalid("preprint authors missing".into()))?;
    ensure(
        authors.iter().all(|a| nonempty(a, 1000)),
        "invalid preprint authors",
    )?;
    file(
        &input.manuscript,
        &format!("/api/v1/preprints/{}/source.md", pin.id),
        license,
    )?;
    let resources = release["resources"]
        .as_array()
        .filter(|r| r.len() <= 500)
        .ok_or_else(|| Error::Invalid("invalid selected resource inventory".into()))?;
    ensure(
        resources
            .iter()
            .all(|r| matches!(s(&r["rights"]), "owned" | "permitted")),
        "reference-only resource is not eligible for permanent archiving",
    )?;
    let selected: Vec<_> = resources
        .iter()
        .filter(|r| r["media"].is_object())
        .collect();
    ensure(
        selected.len() == input.media.len(),
        "archive omits or adds selected public media",
    )?;
    let mut seen = BTreeSet::new();
    let mut total = input.manuscript.bytes;
    for media in &input.media {
        ensure(
            uuid(&media.resource)
                && media.version > 0
                && seen.insert((&media.resource, media.version)),
            "invalid or duplicate selected preprint media",
        )?;
        file(
            &media.file,
            &format!(
                "/api/v1/preprints/{}/resources/{}/{}/file",
                pin.id, media.resource, media.version
            ),
            license,
        )?;
        let matches: Vec<_> = selected
            .iter()
            .filter(|r| r["id"] == media.resource && r["version"] == media.version)
            .collect();
        ensure(
            matches.len() == 1
                && matches[0]["media"]["blob"]["sha256"] == media.file.sha256
                && matches[0]["media"]["blob"]["bytes"] == media.file.bytes,
            "archive media differs from the original selected resource",
        )?;
        total = total.saturating_add(media.file.bytes);
    }
    ensure(
        total <= FILE_CAP as u64,
        "preprint archive exceeds total file quota",
    )?;
    Ok(manifest)
}
fn media_name(media: &MediaDescriptor) -> String {
    format!("media-{}-{}", media.resource, media.version)
}
fn metadata(input: &ArchiveInput, release: &Value, key: &str) -> Value {
    json!({"metadata":{"title":release["title"],"upload_type":"publication","publication_type":"preprint",
        "creators":arr(&release["authors"]).iter().map(|a| json!({"name":a})).collect::<Vec<_>>(),
        "description":format!("<p>{}</p>",html(s(&release["abstract_text"]))),
        "publication_date":s(&release["published_at"]).split('T').next().unwrap_or(""),
        "version":input.release.version.to_string(),"access_right":"open",
        "license":s(&release["license"]).to_ascii_lowercase(),
        "keywords":[key,format!("mathesis-preprint-{}",input.release.paper)],
        "related_identifiers":[{"identifier":format!("{APP}/preprints/{}",input.release.id),"relation":"isSupplementTo","scheme":"url"}]}})
}
fn manifest(work: &Value, identity: &Value, metadata: &Value, consent: &Value) -> Vec<u8> {
    packed(
        &json!({"schema":KIND,"identity":identity,"release_manifest":work["release_manifest"],
        "package":work["package"],"consent":consent,"metadata_sha256":sha(&packed(metadata))}),
    )
}
fn load(release_id: &str, fetch: &dyn Fetch) -> Result<Option<Publication>> {
    ensure(uuid(release_id), "invalid public preprint identity")?;
    let descriptor = match fetch.fetch(&format!("{APP}/api/v1/preprints/{release_id}/archive"), CAP)
    {
        Ok(bytes) => serde_json::from_slice::<Value>(&bytes)?,
        Err(Error::Http { status: 404, .. }) => return Ok(None),
        Err(e) => return Err(e),
    };
    if descriptor.is_null() {
        return Ok(None);
    }
    let input: ArchiveInput = serde_json::from_value(descriptor)?;
    ensure(
        input.release.id == release_id,
        "archive route returned another release",
    )?;
    let release: Value = serde_json::from_slice(
        &fetch.fetch(&format!("{APP}/api/v1/preprints/{release_id}"), CAP)?,
    )?;
    let release_manifest = validate(&input, &release)?;
    let mut files = BTreeMap::new();
    for (name, descriptor) in std::iter::once(("source.md".into(), &input.manuscript))
        .chain(input.media.iter().map(|m| (media_name(m), &m.file)))
    {
        let bytes = fetch.fetch(
            &format!("{APP}{}", descriptor.url),
            descriptor.bytes as usize,
        )?;
        ensure(
            bytes.len() as u64 == descriptor.bytes && sha(&bytes) == descriptor.sha256,
            "preprint archive bytes differ from the consented package",
        )?;
        if name == "source.md" {
            ensure(
                std::str::from_utf8(&bytes).is_ok_and(|s| !s.trim().is_empty()),
                "preprint manuscript must be readable UTF-8",
            )?;
        }
        files.insert(name, bytes);
    }
    // Preserve exact release facts, including contributor identity, source pin,
    // selected resource versions and rights. Never reconstruct them with a model.
    files.insert("release.json".into(), packed(&release_manifest));
    let file_identity: BTreeMap<_, _> = files
        .iter()
        .map(|(n, b)| (n.clone(), json!({"sha256":sha(b),"bytes":b.len()})))
        .collect();
    let identity = json!({"work":input.release.paper,"version":input.release.version,
        "release":input.release,"package_sha256":input.consent.package_sha256,"files":file_identity});
    let key = format!("preprint-archive-{}", compact_digest(&identity));
    let metadata = metadata(&input, &release, &key);
    let work = json!({"archive_kind":KIND,"work":input.release.paper,"current_version":input.release.version,
        "release_manifest":release_manifest,"package":input.package(),"doi":input.doi,"concept_doi":input.concept_doi});
    let consent = serde_json::to_value(&input.consent)?;
    files.insert(
        "mathesis-archive.json".into(),
        manifest(&work, &identity, &metadata, &consent),
    );
    Ok(Some(Publication {
        work,
        detail: json!({"consent":consent}),
        metadata,
        identity,
        files,
        key,
    }))
}
pub(super) fn current(p: &Publication, fetch: &dyn Fetch) -> Result<()> {
    let current = load(s(&p.identity["release"]["id"]), fetch)?
        .ok_or_else(|| Error::Invalid("preprint permanent archive consent is absent".into()))?;
    ensure(
        current.identity == p.identity
            && current.metadata == p.metadata
            && current.consent() == p.consent()
            && current.files == p.files,
        "preprint source, authors, rights or archive consent changed before publication",
    )
}
pub(super) fn valid_original(job: &Value) -> bool {
    let i = &job["identity"];
    job["kind"] == KIND
        && job["work"]["archive_kind"] == KIND
        && job["key"] == format!("preprint-archive-{}", compact_digest(i))
        && i["work"] == job["work"]["work"]
        && i["version"] == job["work"]["current_version"]
        && i["release"]["sha256"] == compact_digest(&job["work"]["release_manifest"])
        && i["package_sha256"] == compact_digest(&job["work"]["package"])
        && job["consent"]["marker"] == CONSENT
        && job["consent"]["release_sha256"] == i["release"]["sha256"]
        && job["consent"]["package_sha256"] == i["package_sha256"]
}
pub(super) fn verify_record(
    record: &Value,
    work: &Value,
    identity: &Value,
    fetch: &dyn Fetch,
) -> Result<Value> {
    let id = id(record)?;
    let doi = format!("10.5281/zenodo.{id}");
    let concept = s(&record["conceptdoi"]);
    let m = &record["metadata"];
    let key = format!("preprint-archive-{}", compact_digest(identity));
    let input: ArchiveInput = serde_json::from_value({
        let mut v = work["package"].clone();
        // Metadata uses only release fields and pin, not consent.
        v["consent"] = json!({"marker":CONSENT,"time":"","release_sha256":"","package_sha256":""});
        v
    })?;
    let expected = metadata(&input, &work["release_manifest"], &key);
    ensure(
        record["doi"] == doi
            && m["doi"] == doi
            && concept != doi
            && numeric_doi(concept).is_ok()
            && record["submitted"] == true
            && record["state"] == "done"
            && [
                "title",
                "creators",
                "description",
                "version",
                "publication_date",
                "access_right",
                "upload_type",
                "publication_type",
                "related_identifiers",
            ]
            .iter()
            .all(|k| m[*k] == expected["metadata"][*k])
            && (m["license"] == expected["metadata"]["license"]
                || m["license"]["id"] == expected["metadata"]["license"])
            && arr(&m["keywords"]).contains(&json!(key)),
        "preprint registry metadata, citation or publication state differs",
    )?;
    let expected_files = identity["files"]
        .as_object()
        .ok_or_else(|| Error::Invalid("preprint file identity absent".into()))?;
    let rows = record["files"]
        .as_array()
        .ok_or_else(|| Error::Invalid("preprint record files absent".into()))?;
    ensure(
        rows.len() == expected_files.len() + 1,
        "preprint public file inventory differs",
    )?;
    let mut verified = json!({});
    let mut seen = BTreeSet::new();
    for row in rows {
        let name = s(&row["key"]);
        ensure(
            seen.insert(name)
                && (expected_files.contains_key(name) || name == "mathesis-archive.json"),
            "unexpected or duplicate public archive file",
        )?;
        if name == "mathesis-archive.json" {
            continue;
        }
        let descriptor = &expected_files[name];
        let url = format!(
            "https://zenodo.org/api/records/{id}/files/{}/content",
            urlpart(name)
        );
        let bytes = fetch.fetch(&url, descriptor["bytes"].as_u64().unwrap_or(0) as usize)?;
        ensure(
            row["size"] == descriptor["bytes"]
                && descriptor["bytes"] == bytes.len()
                && descriptor["sha256"] == sha(&bytes),
            "published preprint file differs from author-consented bytes",
        )?;
        verified[name] = json!({"url":url,"sha256":sha(&bytes),"bytes":bytes.len()});
    }
    Ok(json!({"status":"verified","doi":doi,"concept_doi":concept,"files":verified}))
}
pub(super) fn verify_manifest(
    id: u64,
    work: &Value,
    identity: &Value,
    metadata: &Value,
    consent: &Value,
    fetch: &dyn Fetch,
) -> Result<()> {
    let bytes = fetch.fetch(
        &format!("https://zenodo.org/api/records/{id}/files/mathesis-archive.json/content"),
        CAP,
    )?;
    ensure(
        bytes == manifest(work, identity, metadata, consent),
        "published preprint manifest differs from original intent",
    )
}
pub fn reconcile_release(
    id: &str,
    apply: bool,
    registry: &mut dyn Registry,
    fetch: &dyn Fetch,
    store: &mut dyn Checkpoints,
) -> Result<Value> {
    reconcile_listed(id, None, apply, registry, fetch, store)
}
fn reconcile_listed(
    id: &str,
    listed: Option<(&str, u64)>,
    apply: bool,
    registry: &mut dyn Registry,
    fetch: &dyn Fetch,
    store: &mut dyn Checkpoints,
) -> Result<Value> {
    let Some(p) = load(id, fetch)? else {
        return Ok(json!({"release":id,"status":"not_eligible","publication":"not_performed"}));
    };
    if let Some((paper, version)) = listed {
        ensure(
            p.work["work"] == paper && p.work["current_version"] == version,
            "public preprint listing differs from its immutable archive release",
        )?;
    }
    let mut report = reconcile_publication(p, apply, registry, fetch, store)?;
    report["release"] = json!(id);
    Ok(report)
}
/// Iterate all public releases in edition order. A missing descriptor grants no
/// archive authority, and one failed project does not block unrelated projects.
pub fn reconcile(
    apply: bool,
    registry: &mut dyn Registry,
    fetch: &dyn Fetch,
    store: &mut dyn Checkpoints,
) -> Result<Value> {
    let recovered = if apply {
        recover_originals(fetch, store)?
    } else {
        vec![]
    };
    let mut releases = BTreeMap::new();
    let mut seen = BTreeSet::new();
    let mut before = None::<String>;
    for page in 0..100 {
        let suffix = before
            .as_ref()
            .map(|b| format!("&before={}", urlpart(b)))
            .unwrap_or_default();
        let listing: Value = serde_json::from_slice(
            &fetch.fetch(&format!("{APP}/api/v1/preprints?limit=100{suffix}"), CAP)?,
        )?;
        let rows = listing["items"]
            .as_array()
            .filter(|rows| rows.len() <= 100)
            .ok_or_else(|| Error::Invalid("invalid public preprint listing".into()))?;
        for row in rows {
            let (paper, id) = (s(&row["paper"]), s(&row["id"]));
            let version = row["version"]
                .as_u64()
                .filter(|v| *v > 0)
                .ok_or_else(|| Error::Invalid("invalid preprint edition".into()))?;
            ensure(
                uuid(paper)
                    && uuid(id)
                    && seen.insert(id.to_owned())
                    && releases
                        .insert((paper.to_owned(), version), id.to_owned())
                        .is_none(),
                "duplicate public preprint release or edition",
            )?;
        }
        if listing["next_before"].is_null() {
            break;
        }
        let next = listing["next_before"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 1024)
            .ok_or_else(|| Error::Invalid("invalid preprint cursor".into()))?;
        ensure(
            before.as_deref() != Some(next) && page < 99,
            "preprint listing bound exceeded",
        )?;
        before = Some(next.into());
    }
    let mut entries = Vec::new();
    for ((paper, version), id) in releases {
        let report = reconcile_listed(&id,Some((&paper,version)),apply,registry,fetch,store).unwrap_or_else(|error| {
            let (status,class) = match error {
                Error::Retryable(_) | Error::Http {status:408 | 429 | 500..=599,..} => ("retry_required","transient_read_failure"),
                Error::Uncertain(_) => ("uncertain","checkpoint_outcome_uncertain"),
                Error::Conflict(_) => ("needs_attention","concurrent_checkpoint"),
                _ => ("needs_attention","source_or_archive_binding_failed"),
            };
            json!({"release":id,"work":paper,"version":version,"status":status,"error_class":class,"publication":"not_performed"})
        });
        entries.push(report);
    }
    let index: Vec<_> = entries.iter().filter(|r| r["status"] == "verified").map(|r| json!({"kind":"preprint","id":r["release"],"paper":r["work"],"version":r["version"],"release_sha256":r["identity"]["release"]["sha256"],"package_sha256":r["identity"]["package_sha256"],"doi":r["verified"]["doi"],"concept_doi":r["verified"]["concept_doi"]})).collect();
    Ok(
        json!({"schema":"mathesis.preprint-archive-report.v1","generated_at":now(),"apply":apply,"configured":registry.configured(),"entries":entries,"recovered_originals":recovered,
        "archive_index":{"schema":"mathesis.preprint-archive-index.v1","entries":index}}),
    )
}
pub fn run(output: &Path, apply: bool) -> Result<Value> {
    let mut registry = Zenodo::environment()?;
    let http = Http::new()?;
    let core_configured = std::env::var("PUBLISHER_CORE_TOKEN").is_ok_and(|s| !s.is_empty())
        || std::env::var("PUBLISHER_CORE_APP_ID").is_ok_and(|s| !s.is_empty());
    let report = if apply && (registry.configured() || core_configured) {
        let mut api = Github::environment()?;
        let mut ledger = Ledger::new(&mut api, "production-state")?;
        reconcile(true, &mut registry, &http, &mut ledger)?
    } else {
        reconcile(apply, &mut registry, &http, &mut ReadOnly)?
    };
    write(output, &report)?;
    write(
        &output.with_extension("summary.json"),
        &super::summary(&report)?,
    )?;
    Ok(report)
}
/// Reports are candidate identities only. Rejoin immutable release, consent,
/// registry metadata and every public file before exporting a DOI sidecar.
pub fn verified_index(report: &Value, fetch: &dyn Fetch) -> Result<Value> {
    ensure(
        report["schema"] == "mathesis.preprint-archive-report.v1",
        "invalid preprint archive report",
    )?;
    let mut entries = Vec::new();
    let rows = report["entries"]
        .as_array()
        .filter(|r| r.len() <= 10_000)
        .ok_or_else(|| Error::Invalid("invalid preprint archive outcomes".into()))?;
    for row in rows.iter().filter(|r| r["status"] == "verified") {
        let p = load(s(&row["release"]), fetch)?
            .ok_or_else(|| Error::Invalid("archive source no longer eligible".into()))?;
        ensure(
            row["identity"] == p.identity && row["consent"] == p.consent(),
            "archive report source or consent differs",
        )?;
        let verified = verify_public(numeric_doi(s(&row["verified"]["doi"]))?, &p, fetch)?;
        ensure(
            verified == row["verified"],
            "archive report registry readback differs",
        )?;
        current(&p, fetch)?;
        entries.push(json!({"kind":"preprint","id":row["release"],"paper":p.work["work"],"version":p.work["current_version"],
            "release_sha256":p.identity["release"]["sha256"],"package_sha256":p.identity["package_sha256"],
            "doi":verified["doi"],"concept_doi":verified["concept_doi"]}));
    }
    Ok(json!({"schema":"mathesis.preprint-archive-index.v1","entries":entries}))
}
pub fn join_stage(stage: &Path, index: &Value) -> Result<()> {
    let rows = read(&stage.join("preprints/index.json"))?;
    for entry in arr(&index["entries"]) {
        ensure(
            arr(&rows["repositories"]).iter().any(|repo| {
                repo["paper"] == entry["paper"]
                    && arr(&repo["releases"]).iter().any(|r| {
                        r["id"] == entry["id"]
                            && r["version"] == entry["version"]
                            && r["sha256"] == entry["release_sha256"]
                    })
            }),
            "archive DOI does not join the frozen public preprint stage",
        )?;
    }
    Ok(())
}
/// Established exact citation rows survive absent reports and later editions.
pub fn merge_index(previous: &Value, current: &Value) -> Result<Value> {
    let mut rows = BTreeMap::new();
    let mut versions = BTreeMap::new();
    let mut concepts = BTreeMap::new();
    for index in [previous, current] {
        ensure(
            index["schema"] == "mathesis.preprint-archive-index.v1",
            "invalid preprint DOI index",
        )?;
        let entries = index["entries"]
            .as_array()
            .filter(|a| a.len() <= 10_000)
            .ok_or_else(|| Error::Invalid("invalid preprint DOI index entries".into()))?;
        for row in entries {
            ensure(
                row["kind"] == "preprint"
                    && uuid(s(&row["id"]))
                    && uuid(s(&row["paper"]))
                    && row["version"].as_u64().is_some_and(|v| v > 0)
                    && ["release_sha256", "package_sha256"]
                        .iter()
                        .all(|k| matches(r"^[a-f0-9]{64}$", s(&row[*k])))
                    && numeric_doi(s(&row["doi"])).is_ok()
                    && numeric_doi(s(&row["concept_doi"])).is_ok()
                    && row["doi"] != row["concept_doi"],
                "invalid exact preprint citation",
            )?;
            if let Some(old) = rows.insert(s(&row["id"]).to_owned(), row.clone()) {
                ensure(
                    old == *row,
                    "original preprint DOI sidecar cannot be replaced",
                )?;
            }
            let version = (
                s(&row["paper"]).to_owned(),
                row["version"].as_u64().unwrap(),
            );
            if let Some(old) = versions.insert(version, row["id"].clone()) {
                ensure(
                    old == row["id"],
                    "preprint edition cannot acquire another identity",
                )?;
            }
            if let Some(old) =
                concepts.insert(s(&row["paper"]).to_owned(), row["concept_doi"].clone())
            {
                ensure(
                    old == row["concept_doi"],
                    "preprint concept lineage cannot be replaced",
                )?;
            }
        }
    }
    Ok(
        json!({"schema":"mathesis.preprint-archive-index.v1","entries":rows.into_values().collect::<Vec<_>>()}),
    )
}
