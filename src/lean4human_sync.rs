//! Mathesis-owned, bounded consumption of Lean4Human's existing publication API.
//! No receiver change, fabricated source review, proof submission or credit write.
use crate::{
    common::*,
    github::{Github, Http, Ledger, APP},
    paper_pipeline::direct::template as target_template,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use reqwest::{blocking::Client, redirect::Policy};
use serde_json::{json, Value};
use std::{collections::BTreeMap, io::Read, path::Path, time::Duration};

pub mod results;
pub mod review;
mod transport;
use transport::Publisher;
#[cfg(test)]
mod tests;

const SCHEMA: &str = "mathesis.lean4human-sync.v1";
const DESTINATION: &str = "https://lean4human.org";
const STATE: &str = "lean4human-sync/state.json";
const MAX_REQUEST: usize = 256 * 1024;
const MAX_RESPONSE: usize = 2 * 1024 * 1024;
const HOUR: i64 = 3600;

struct Candidate {
    identity: String,
    fingerprint: String,
    package_sha256: String,
    target_sha256: String,
    environment: Value,
    priority: u8,
    request: Vec<u8>,
    needs_source_form: bool,
    package: Vec<u8>,
    catalog_revision: Option<String>,
}
impl Candidate {
    /// A previously admitted request may predate form tags. Reconstruct that
    /// single historical mapping only for the same frozen source and digest.
    fn select_frozen_request(&mut self, record: &Value) -> Result<bool> {
        if record["packageSha256"] != self.package_sha256
            || record["entryFingerprint"] != self.fingerprint
        {
            return Ok(false);
        }
        if record["requestSha256"] == sha(&self.request) {
            return Ok(true);
        }

        let mut content: Value = serde_json::from_slice(&self.request)?;
        content
            .as_object_mut()
            .expect("publication object")
            .shift_remove("tags");
        let original = serde_json::to_vec(&content)?;
        if record["requestSha256"] != sha(&original) {
            return Ok(false);
        }
        self.request = original;
        Ok(true)
    }
}

struct Inventory {
    candidates: BTreeMap<String, Candidate>,
    identities: std::collections::BTreeSet<String>,
    report: Value,
}

fn digest(value: &Value) -> String {
    sha(&serde_json::to_vec(&sorted(value)).expect("JSON value"))
}
fn entry_fingerprint(row: &Value) -> Result<String> {
    let mut normalized = row.clone();
    // Mathesis decodes these protocol fields as DateTime<Utc>; its API emits Z
    // where Catalog can emit +00:00. Normalize only those typed timestamps.
    // Manuscript/Lean strings, hashes, authors and all other fields stay exact.
    for pointer in [
        "/template/lean_check/checked_at",
        "/template/coverage/comparison/checked_at",
    ] {
        if let Some(value) = normalized.pointer_mut(pointer) {
            let date = chrono::DateTime::parse_from_rfc3339(s(value))
                .map_err(|_| Error::Invalid("invalid preparation evidence timestamp".into()))?;
            *value = json!(date
                .with_timezone(&chrono::Utc)
                .to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true));
        }
    }
    Ok(digest(&normalized))
}
fn checked_text(value: &Value, cap: usize) -> Result<&str> {
    let text = value
        .as_str()
        .filter(|v| !v.trim().is_empty() && v.len() <= cap && !v.contains('\0'))
        .ok_or_else(|| Error::Invalid("missing or oversized publication text".into()))?;
    Ok(text)
}
fn hash(value: &Value) -> Result<&str> {
    let text = s(value);
    ensure(matches(r"^[a-f0-9]{64}$", text), "invalid source digest")?;
    Ok(text)
}
fn slug(title: &str, identity: &str) -> String {
    let mut result = String::new();
    for word in title.split(|c: char| !c.is_ascii_alphanumeric()) {
        if word.is_empty() {
            continue;
        }
        let available = 63 - result.len() - usize::from(!result.is_empty());
        if available == 0 {
            break;
        }
        if !result.is_empty() {
            result.push('-');
        }
        result.push_str(&word[..word.len().min(available)]);
        if result.len() == 63 {
            break;
        }
    }
    if !result.bytes().any(|c| c.is_ascii_alphabetic()) {
        return format!("MathesisTarget-{}", &sha(identity.as_bytes())[..12]);
    }
    result
}

fn candidate(root: &Path, row: &Value) -> Result<Candidate> {
    let identity = checked_text(&row["identity"], 2048)?.to_owned();
    ensure(row["status"] == "prepared", "unexpected preparation state")?;
    let target = &row["target"];
    let template = &row["template"];
    ensure(
        template["schema"] == "mathesis.formalization-target-template.v1"
            && template["lean_check"]["state"] == "passed"
            && template["lean_check"]["closed_prop_guard"] == true
            && template["lean_check"]["target_sha256"] == target["sha256"],
        "statement check pending or not bound to this target",
    )?;
    ensure(
        template["coverage"]["comparison"]["relation"] != "covered",
        "covered target is reference data",
    )?;
    let reviewed_role = s(&template["role"]);
    ensure(
        target_template::kind_status(reviewed_role)
            == Some((s(&target["kind"]), s(&template["status"]))),
        "source-audited role, status and target kind must agree",
    )?;
    let lean = checked_text(&target["lean"], 65536)?;
    ensure(
        sha(lean.as_bytes()) == hash(&target["sha256"])?,
        "target bytes differ",
    )?;
    checked_text(&target["environment"]["lean_toolchain"], 200)?;
    full_sha(s(&target["environment"]["mathlib_revision"]))?;
    // The current receiver chooses its own environment; custom upstream libraries
    // cannot be silently dropped. Ready readback also compares the actual pins.
    ensure(
        target["environment"]
            .get("libraries")
            .is_none_or(|v| v.as_array().is_some_and(Vec::is_empty)),
        "receiver publication API cannot select additional libraries",
    )?;
    let package_hash = hash(&row["package"]["sha256"])?;
    let path = s(&row["package"]["path"]);
    ensure(
        matches(r"^prepared-paper-targets/[a-f0-9]{64}\.json$", path),
        "invalid public package path",
    )?;
    let bytes = read_cap(&root.join(path), MAX_RESPONSE)?;
    ensure(sha(&bytes) == package_hash, "public package digest differs")?;
    let package: Value = serde_json::from_slice(&bytes)?;
    ensure(
        package["schema"] == "mathesis.prepared-paper-target-package.v1"
            && [
                "identity",
                "work",
                "version",
                "archive_sha256",
                "repository",
                "source",
                "target",
            ]
            .into_iter()
            .all(|field| package[field] == row[field]),
        "public package is not bound to this inventory entry",
    )?;
    let source = checked_text(&package["source_utf8"], MAX_RESPONSE)?;
    crate::preprint_source::validate_prepared(&package)?;
    ensure(
        sha(source.as_bytes()) == hash(&row["source"]["sha256"])?
            && row["source"]["bytes"].as_u64() == Some(source.len() as u64),
        "original source bytes differ",
    )?;
    hash(&row["archive_sha256"])?;
    full_sha(s(&row["source"]["revision"]))?;
    let source_url = checked_text(&row["source"]["url"], 4096)?;
    ensure(
        source_url.starts_with("https://github.com/mathesis-papers/"),
        "unexpected public source origin",
    )?;
    let authors = row["source"]["authors"]
        .as_array()
        .filter(|a| !a.is_empty() && a.len() <= 128)
        .ok_or_else(|| Error::Invalid("missing original authors".into()))?;
    for author in authors {
        checked_text(author, 30000)?;
    }
    let reading = &target["reading"];
    for locale in ["en", "zh"] {
        checked_text(&reading[locale]["title"], 320)?;
        checked_text(&reading[locale]["statement"], 32768)?;
    }
    let assumptions = [
        "definitions",
        "domains",
        "quantifiers",
        "assumptions",
        "boundaries",
        "nonvacuity",
        "prerequisites",
    ]
    .into_iter()
    .map(|field| checked_text(&template["fields"][field], 32768).map(|v| format!("{field}: {v}")))
    .collect::<Result<Vec<_>>>()?
    .join("\n\n");
    ensure(
        assumptions.len() <= 32768,
        "assumptions exceed receiver limit",
    )?;
    let mut value = json!({});
    for locale in ["en", "zh"] {
        let motivation = checked_text(&reading[locale]["motivation"], 30000)?;
        let contribution = checked_text(&reading[locale]["contribution"], 30000)?;
        let text = format!("{motivation}\n\n{contribution}");
        ensure(
            text.len() <= 30000,
            "mathematical value exceeds receiver limit",
        )?;
        value[locale] = json!(text);
    }
    // Readers get a citation and fixed manuscript link. The complete original
    // public package is retained privately beside the immutable API request.
    let source_note = format!(
        "Mathesis: {}, version {}.\nOriginal manuscript: {}\nStatement location: {}\nMathesis target: {}\nSource SHA-256: {}\nTarget SHA-256: {}\nPublic package SHA-256: {}",
        s(&row["work"]), row["version"], source_url,
        checked_text(&row["source"]["locator"],30000)?, identity,
        s(&row["source"]["sha256"]),s(&target["sha256"]),package_hash
    );
    ensure(
        source_note.len() <= 8192,
        "source provenance exceeds receiver limit",
    )?;
    let form = match (
        reviewed_role == target_template::OPEN_ROLE,
        package.get("source_form"),
    ) {
        (false, None) => Some(
            json!({"category":"form","key":"proved-in-source","en":"Proved in the original source","zh":"原文已证"}),
        ),
        (true, Some(key)) if key == "open-question" => Some(
            json!({"category":"form","key":"open-question","en":"Open question","zh":"开放问题"}),
        ),
        (true, Some(key)) if key == "conjecture" => {
            Some(json!({"category":"form","key":"conjecture","en":"Conjecture","zh":"猜想"}))
        }
        (true, None) => None, // an immutable historical request can still be reconciled
        _ => {
            return Err(Error::Invalid(
                "open source form conflicts with reviewed role".into(),
            ))
        }
    };
    let needs_source_form = form.is_none();
    let mut content = json!({
        "title":reading["en"]["title"],"statement":reading["en"]["statement"],
        "statementSlug":slug(s(&reading["en"]["title"]), &identity),
        "translations":{"zh":{"title":reading["zh"]["title"],"statement":reading["zh"]["statement"]}},
        "source":source_note,"assumptions":assumptions,"leanInputKind":"file","leanStatement":lean,
        "targetRegistration":{"kind":target["kind"],"authors":authors,
            "locator":checked_text(&row["source"]["locator"],30000)?,
            "priorCredit":checked_text(&row["source"]["prior_credit"],30000)?,"value":value}
    });
    if let Some(form) = form {
        content["tags"] = json!([form]);
    }
    let request = serde_json::to_vec(&content)?;
    ensure(
        request.len() <= MAX_REQUEST,
        "publication exceeds receiver body limit",
    )?;
    Ok(Candidate {
        identity,
        fingerprint: entry_fingerprint(row)?,
        package_sha256: package_hash.into(),
        target_sha256: s(&target["sha256"]).into(),
        environment: target["environment"].clone(),
        priority: match s(&row["selection"]["priority"]) {
            "start_here" => 0,
            "next" => 1,
            _ => 2,
        },
        request,
        needs_source_form,
        package: bytes,
        catalog_revision: None,
    })
}

fn inventory(root: &Path) -> Result<Inventory> {
    let bytes = read_cap(
        &root.join("prepared-paper-targets-index.json"),
        32 * 1024 * 1024,
    )?;
    let index: Value = serde_json::from_slice(&bytes)?;
    ensure(
        index["schema"] == "mathesis.prepared-paper-targets-index.v1",
        "unexpected preparation inventory schema",
    )?;
    let rows = index["targets"]
        .as_array()
        .filter(|r| r.len() <= 10000)
        .ok_or_else(|| Error::Invalid("invalid preparation inventory".into()))?;
    let mut identities = std::collections::BTreeSet::new();
    let revision = cmd(&["git", "rev-parse", "HEAD"], Some(root))
        .ok()
        .filter(|v| full_sha(v).is_ok());
    let mut candidates = BTreeMap::new();
    let mut blocked = Vec::new();
    let mut counts = BTreeMap::<String, usize>::new();
    for row in rows {
        let identity = checked_text(&row["identity"], 2048)?;
        ensure(
            identities.insert(identity.to_owned()),
            "duplicate preparation identity",
        )?;
        let reason = if row["template"]["coverage"]["comparison"]["relation"] == "covered" {
            Some("reference_only".to_owned())
        } else if row["template"]["lean_check"]["state"] != "passed" {
            Some("statement_check_pending".to_owned())
        } else {
            match candidate(root, row) {
                Ok(mut c) => {
                    c.catalog_revision = revision.clone();
                    let reason = c
                        .needs_source_form
                        .then(|| "ambiguous_original_source_form".to_owned());
                    candidates.insert(identity.to_owned(), c);
                    reason
                }
                Err(error) => Some(format!("invalid_candidate: {error}")),
            }
        };
        if let Some(reason) = reason {
            *counts.entry(reason.clone()).or_default() += 1;
            if blocked.len() < 20 {
                blocked.push(json!({"identity":identity,"reason":reason}));
            }
        }
    }
    let report = json!({"schema":SCHEMA,"mode":"plan","snapshot_sha256":sha(&bytes),"catalog_revision":revision,"generated_at":index["generated_at"],
        "total":rows.len(),"locally_publishable":candidates.values().filter(|c| !c.needs_source_form).count(),"blocked_counts":counts,"blocked_sample":blocked,
        "live_sources_checked":false,"remote_mutations":0});
    Ok(Inventory {
        candidates,
        identities,
        report,
    })
}

pub fn plan(root: &Path) -> Result<Value> {
    Ok(inventory(root)?.report)
}

/// Freeze one operator publication for the existing personal NyxID proxy.
/// The HTTP caller uses the same UUID/body as the unattended sender.
pub fn prepare(root: &Path, identity: &str, subject: &str, directory: &Path) -> Result<Value> {
    let mut inv = inventory(root)?;
    let candidate = inv
        .candidates
        .get_mut(identity)
        .ok_or_else(|| Error::Invalid("selected target is not locally publishable".into()))?;
    let live = transport::source(&Http::new()?, identity)?
        .ok_or_else(|| Error::Invalid("selected source is not currently public".into()))?;
    ensure(
        entry_fingerprint(&live)? == candidate.fingerprint,
        "selected public source changed",
    )?;
    freeze_personal(candidate, subject, directory)
}

fn freeze_personal(candidate: &mut Candidate, subject: &str, directory: &Path) -> Result<Value> {
    use fs2::FileExt;
    ensure(
        !subject.is_empty() && subject.len() <= 512 && !subject.contains(['\r', '\n', '\0']),
        "expected personal subject required",
    )?;
    let key = sha(candidate.identity.as_bytes());
    let directory = directory.join(&key);
    std::fs::create_dir_all(&directory)?;
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(directory.join("prepare.lock"))?;
    lock.try_lock_exclusive()
        .map_err(|_| Error::Conflict("another operator owns this pilot preparation".into()))?;
    let state_path = directory.join("state.json");
    let request_path = directory.join("request.json");
    let state = if state_path.exists() {
        let state = read(&state_path)?;
        ensure(
            state["schema"] == SCHEMA
                && state["subject"] == subject
                && state["destination"] == DESTINATION
                && state["record"]["identity"] == candidate.identity
                && candidate.select_frozen_request(&state["record"])?
                && state["record"]["idempotencyKey"] == uuid(&key),
            "original pilot identity or payload changed",
        )?;
        state
    } else {
        ensure(
            !candidate.needs_source_form,
            "ambiguous original source form requires original journal or source review",
        )?;
        if request_path.exists() {
            // A process may have frozen the bytes and exited before the state write.
            let original = read_cap(&request_path, MAX_RESPONSE)?;
            let mut record = new_record(candidate, &key, 0);
            record["requestSha256"] = json!(sha(&original));
            ensure(
                candidate.select_frozen_request(&record)?,
                "original pilot bytes differ",
            )?;
        }
        json!({"schema":SCHEMA,"subject":subject,"destination":DESTINATION,"record":new_record(candidate,&key,chrono::Utc::now().timestamp())})
    };
    for (name, bytes) in [
        ("request.json", &candidate.request),
        ("source-package.json", &candidate.package),
    ] {
        let path = directory.join(name);
        if path.exists() {
            ensure(
                read_cap(&path, MAX_RESPONSE)? == *bytes,
                "original pilot bytes differ",
            )?;
        } else {
            atomic(&path, bytes)?;
        }
    }
    if !state_path.exists() {
        write(&state_path, &state)?;
    }
    let result = json!({"schema":SCHEMA,"mode":"prepare","identity":candidate.identity,"subject":subject,
        "idempotency_key":state["record"]["idempotencyKey"],"request_sha256":sha(&candidate.request),
        "target_sha256":candidate.target_sha256,"request_file":directory.join("request.json"),
        "state_file":state_path,"remote_mutations":0,"live_sources_checked":true});
    FileExt::unlock(&lock)?;
    Ok(result)
}

trait Journal {
    fn load(&mut self) -> Result<Option<Value>>;
    fn artifact(&mut self, path: &str) -> Result<Vec<u8>>;
    fn save(&mut self, state: &Value, files: BTreeMap<String, Vec<u8>>) -> Result<()>;
}
impl Journal for Ledger<'_> {
    fn load(&mut self) -> Result<Option<Value>> {
        self.get_bytes(STATE)?
            .map(|b| Ok(serde_json::from_slice(&b)?))
            .transpose()
    }
    fn artifact(&mut self, path: &str) -> Result<Vec<u8>> {
        self.get_bytes(path)?
            .ok_or_else(|| Error::Invalid("original sync request missing".into()))
    }
    fn save(&mut self, state: &Value, files: BTreeMap<String, Vec<u8>>) -> Result<()> {
        self.put_lean4human_sync(state, files)
    }
}

// A successful CAS write already confirms these immutable bytes. A subsequent
// branch read can briefly lag that commit on a different GitHub read replica.
// Keep acknowledged artifacts for this run; never cache a rejected write or
// replace the ledger's held checkpoint fence.
struct SyncJournal<'a> {
    ledger: Ledger<'a>,
    acknowledged: BTreeMap<String, Vec<u8>>,
    observation: bool,
}
impl<'a> SyncJournal<'a> {
    fn new(ledger: Ledger<'a>) -> Self {
        Self {
            ledger,
            acknowledged: BTreeMap::new(),
            observation: false,
        }
    }
    fn observation(ledger: Ledger<'a>) -> Self {
        Self {
            observation: true,
            ..Self::new(ledger)
        }
    }
}
impl Journal for SyncJournal<'_> {
    fn load(&mut self) -> Result<Option<Value>> {
        Journal::load(&mut self.ledger)
    }
    fn artifact(&mut self, path: &str) -> Result<Vec<u8>> {
        if let Some(bytes) = self.acknowledged.get(path) {
            return Ok(bytes.clone());
        }
        Journal::artifact(&mut self.ledger, path)
    }
    fn save(&mut self, state: &Value, files: BTreeMap<String, Vec<u8>>) -> Result<()> {
        if self.observation {
            self.ledger
                .put_lean4human_observation(state, files.clone())?;
        } else {
            Journal::save(&mut self.ledger, state, files.clone())?;
        }
        self.acknowledged.extend(files);
        Ok(())
    }
}
struct Reply {
    status: u16,
    bytes: Vec<u8>,
    retry_at: Option<i64>,
}
trait Receiver {
    fn source(&mut self, identity: &str) -> Result<Option<Value>>;
    fn publish(&mut self, key: &str, request: &[u8], recover: Option<&str>) -> Result<Reply>;
    fn ready(&mut self, receipt: &Value, candidate: &Candidate) -> Result<Value>;
    fn publication(&mut self, _id: &str) -> Result<Reply> {
        Err(Error::Dependency("publication read unavailable".into()))
    }
}

// Adopt an already accepted pilot using a live management read, with no POST.
// The same frozen request and caller remain the authority for later retries.
fn adopt_with(
    root: &Path,
    subject: &str,
    identity: &str,
    pilot: &Value,
    original_receipt: &[u8],
    clock: i64,
    journal: &mut dyn Journal,
    receiver: &mut dyn Receiver,
) -> Result<Value> {
    ensure(
        pilot["schema"] == SCHEMA
            && pilot["destination"] == DESTINATION
            && pilot["subject"] == subject
            && pilot["record"]["identity"] == identity,
        "original pilot identity differs",
    )?;
    let mut inv = inventory(root)?;
    let candidate = inv
        .candidates
        .get_mut(identity)
        .ok_or_else(|| Error::Invalid("pilot source is not currently eligible".into()))?;
    let key = sha(identity.as_bytes());
    ensure(
        candidate.select_frozen_request(&pilot["record"])?
            && pilot["record"]["idempotencyKey"] == uuid(&key),
        "original pilot request or key changed",
    )?;
    let mut record = pilot["record"].clone();
    let original = Reply {
        status: 200,
        bytes: original_receipt.to_vec(),
        retry_at: None,
    };
    ensure(
        observe(&mut record, &original, candidate, subject)?,
        "pilot has no bound publication",
    )?;
    let reply = receiver.publication(s(&record["remote"]["id"]))?;
    ensure(reply.status == 200, "live pilot publication read failed")?;
    ensure(
        observe(&mut record, &reply, candidate, subject)?,
        "live pilot publication differs",
    )?;
    let mut state = journal.load()?.unwrap_or_else(|| json!({"schema":SCHEMA,"destination":DESTINATION,"subject":subject,"records":{},"nextAttemptAt":0}));
    ensure(
        state["schema"] == SCHEMA
            && state["destination"] == DESTINATION
            && state["subject"] == subject
            && state["records"].is_object(),
        "pilot publisher differs from durable sync identity",
    )?;
    if let Some(previous) = state["records"].get(&key) {
        ensure(
            previous["requestSha256"] == record["requestSha256"]
                && previous["packageSha256"] == record["packageSha256"]
                && previous["idempotencyKey"] == record["idempotencyKey"],
            "original pilot bytes or key changed",
        )?;
        let mut checked = previous.clone();
        ensure(
            observe(&mut checked, &reply, candidate, subject)?,
            "saved pilot publication differs",
        )?;
        record = checked;
    }
    let path = format!("lean4human-sync/receipts/{}.json", sha(&reply.bytes));
    record["receiptPath"] = json!(path);
    record["httpStatus"] = json!(reply.status);
    record["observedAt"] = json!(clock);
    record["nextAttemptAt"] = json!(clock + HOUR);
    let publication = record["remote"].clone();
    state["records"][&key] = record;
    let mut files = original_files(candidate, &key);
    files.insert(path, reply.bytes);
    files.insert(
        format!("lean4human-sync/receipts/{}.json", sha(original_receipt)),
        original_receipt.to_vec(),
    );
    journal.save(&state, files)?;
    Ok(
        json!({"schema":SCHEMA,"mode":"adopt","identity":identity,"remote_mutations":0,"publication":publication,"records":summary(&state)}),
    )
}

pub fn adopt(root: &Path, identity: &str, directory: &Path, receipt: &Path) -> Result<Value> {
    let subject = configured_subject()?;
    let pilot = read(&directory.join("state.json"))?;
    for (name, field) in [
        ("request.json", "requestSha256"),
        ("source-package.json", "packageSha256"),
    ] {
        ensure(
            sha(&read_cap(&directory.join(name), MAX_RESPONSE)?) == pilot["record"][field],
            "frozen pilot file digest differs",
        )?;
    }
    let bytes = read_cap(receipt, MAX_RESPONSE)?;
    let mut receiver = Publisher::environment(&subject)?;
    let mut github = Github::environment()?;
    let mut journal = SyncJournal::new(Ledger::new(&mut github, "production-state")?);
    adopt_with(
        root,
        &subject,
        identity,
        &pilot,
        &bytes,
        chrono::Utc::now().timestamp(),
        &mut journal,
        &mut receiver,
    )
}

fn uuid(key: &str) -> String {
    let mut hex = key.as_bytes()[..32].to_vec();
    hex[12] = b'8'; // UUIDv8: application-defined SHA-256 identity.
    hex[16] = b'8';
    let h = String::from_utf8(hex).expect("hex");
    format!(
        "{}-{}-{}-{}-{}",
        &h[..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..]
    )
}
fn request_path(key: &str) -> String {
    format!("lean4human-sync/requests/{key}.json")
}
fn original_files(candidate: &Candidate, key: &str) -> BTreeMap<String, Vec<u8>> {
    BTreeMap::from([
        (request_path(key), candidate.request.clone()),
        (
            format!("lean4human-sync/packages/{}.json", candidate.package_sha256),
            candidate.package.clone(),
        ),
    ])
}
fn operation_started(record: &Value) -> bool {
    record["remote"].is_object() || record["attempts"].as_u64().unwrap_or(0) > 0
}

fn observe(
    record: &mut Value,
    reply: &Reply,
    candidate: &Candidate,
    subject: &str,
) -> Result<bool> {
    let receipt: Value = match serde_json::from_slice(&reply.bytes) {
        Ok(v) => v,
        Err(_) => return Ok(false),
    };
    if receipt.get("id").is_none() {
        return Ok(false);
    }
    ensure(
        matches(r"^[a-f0-9]{24}$", s(&receipt["id"])),
        "invalid receiver publication ID",
    )?;
    ensure(
        matches(
            r"^L4H-[0-9]{8}-[0-9]{6}-(?:[0-9A-F]{2}){2,8}-[A-Za-z0-9]+(?:-[A-Za-z0-9]+)*$",
            s(&receipt["problemId"]),
        ),
        "invalid receiver problem number",
    )?;
    let content: Value = serde_json::from_slice(&candidate.request)?;
    ensure(
        receipt["publishedBy"] == subject
            && (content.get("tags").is_none()
                || receipt["content"]["tags"].as_array().is_some_and(|tags| {
                    tags.iter()
                        .filter(|tag| {
                            tag["category"] == "form"
                                && matches!(
                                    s(&tag["key"]),
                                    "proved-in-source"
                                        | "open-question"
                                        | "conjecture"
                                        | "definition"
                                        | "other"
                                )
                        })
                        .map(|tag| &tag["key"])
                        .eq(std::iter::once(&content["tags"][0]["key"]))
                }))
            && [
                "title",
                "statement",
                "assumptions",
                "source",
                "leanInputKind",
                "leanStatement",
                "targetRegistration",
            ]
            .into_iter()
            .all(|field| receipt["content"][field] == content[field])
            && receipt["content"]["translations"]["zh"]["title"]
                == content["translations"]["zh"]["title"]
            && receipt["content"]["translations"]["zh"]["statement"]
                == content["translations"]["zh"]["statement"],
        "receiver publication binding differs",
    )?;
    if let Some(previous) = record.get("remote") {
        ensure(
            previous["id"] == receipt["id"] && previous["problemId"] == receipt["problemId"],
            "receiver changed original publication identity",
        )?;
        if previous["repositoryId"].is_string() {
            ensure(
                previous["repositoryId"] == receipt["repository"]["id"],
                "receiver changed repository identity",
            )?;
        }
        ensure(
            previous["stage"] != "ready" || receipt["stage"] == "ready",
            "receiver regressed an admitted publication",
        )?;
    }
    let stage = s(&receipt["stage"]);
    ensure(
        ["queued", "provisioning", "failed", "ready", "deleted"].contains(&stage),
        "unknown receiver publication stage",
    )?;
    record["remote"] = json!({"id":receipt["id"],"problemId":receipt["problemId"],"stage":stage,
        "repositoryId":receipt["repository"]["id"],"provisioning":receipt["provisioning"]});
    record["status"] = json!(if stage == "deleted" {
        "attention"
    } else if stage == "failed" {
        "receiver_failed"
    } else if stage == "ready" {
        "awaiting_public_readback"
    } else {
        "accepted"
    });
    if stage == "failed" {
        record["lastError"] = json!("receiver_provisioning_failed");
    }
    Ok(true)
}

#[derive(Clone, Copy)]
enum SyncMode<'a> {
    Reconcile,
    Observe(Option<&'a str>),
}

fn reconcile_with(
    root: &Path,
    subject: &str,
    limit: usize,
    max_in_flight: usize,
    clock: i64,
    journal: &mut dyn Journal,
    receiver: &mut dyn Receiver,
) -> Result<Value> {
    reconcile_selected_with(
        root,
        subject,
        limit,
        max_in_flight,
        clock,
        journal,
        receiver,
        SyncMode::Reconcile,
    )
}

// Observation only reads saved IDs. It cannot publish or recover, including
// when a prior send lost its response and still has no confirmed receiver ID.
fn reconcile_selected_with(
    root: &Path,
    subject: &str,
    limit: usize,
    max_in_flight: usize,
    clock: i64,
    journal: &mut dyn Journal,
    receiver: &mut dyn Receiver,
    mode: SyncMode<'_>,
) -> Result<Value> {
    let observe_only = matches!(mode, SyncMode::Observe(_));
    let identity_filter = match mode {
        SyncMode::Observe(identity) => identity,
        SyncMode::Reconcile => None,
    };
    ensure((1..=25).contains(&limit), "sync limit must be 1..25")?;
    ensure(
        (1..=10000).contains(&max_in_flight),
        "max in flight must be 1..10000",
    )?;
    ensure(
        !subject.is_empty() && subject.len() <= 512,
        "configured publisher subject required",
    )?;
    let mut inv = inventory(root)?;
    let mut state=journal.load()?.unwrap_or_else(||json!({"schema":SCHEMA,"destination":DESTINATION,"subject":subject,"records":{},"nextAttemptAt":0}));
    ensure(state["schema"]==SCHEMA && state["destination"]==DESTINATION && state["subject"]==subject && state["records"].is_object(),
        "sync destination or publisher subject changed; reconcile the original publisher before sending")?;
    let mut report = inv.report.clone();
    report["mode"] = json!(if observe_only { "observe" } else { "reconcile" });
    report["live_source_checks"] = json!(0);
    report["remote_mutations"] = json!(0);
    report["publication_reads"] = json!(0);
    if let Some(identity) = identity_filter {
        ensure(
            state["records"][sha(identity.as_bytes())]["identity"] == identity,
            "observation requires an existing original record",
        )?;
    }
    if state["nextAttemptAt"].as_i64().unwrap_or(0) > clock {
        report["waiting_until"] = state["nextAttemptAt"].clone();
        report["records"] = summary(&state);
        return Ok(report);
    }
    let mut changed = false;
    for (key, record) in state["records"].as_object_mut().unwrap() {
        let identity = s(&record["identity"]);
        ensure(
            sha(identity.as_bytes()) == *key,
            "corrupt sync identity index",
        )?;
        ensure(
            record["idempotencyKey"] == uuid(key),
            "saved publication key differs from original identity",
        )?;
        let source_state = if let Some(candidate) = inv.candidates.get_mut(identity) {
            if candidate.select_frozen_request(record)? {
                "current"
            } else {
                "changed"
            }
        } else if inv.identities.contains(identity) {
            "ineligible"
        } else {
            "missing_from_snapshot"
        };
        if record["sourceState"] != source_state {
            record["sourceState"] = json!(source_state);
            changed = true;
        }
    }
    if changed {
        journal.save(&state, BTreeMap::new())?;
    }
    let active = state["records"]
        .as_object()
        .unwrap()
        .values()
        .filter(|r| operation_started(r) && !["ready", "attention"].contains(&s(&r["status"])))
        .count();
    let mut slots = max_in_flight.saturating_sub(active);
    let mut queue = Vec::new();
    for c in inv.candidates.values() {
        let key = sha(c.identity.as_bytes());
        let r = &state["records"][&key];
        if observe_only
            && (r["remote"]["id"].as_str().is_none()
                || identity_filter.is_some_and(|id| id != c.identity))
        {
            continue;
        }
        if r.is_null() && c.needs_source_form {
            continue;
        }
        if !r.is_null()
            && (r["sourceState"] != "current"
                || r["status"] == "attention"
                || r["nextAttemptAt"].as_i64().unwrap_or(0) > clock)
        {
            continue;
        }
        if !operation_started(r) && slots == 0 {
            continue;
        }
        queue.push((
            u8::from(
                !observe_only
                    && r["remote"]["stage"] != "failed"
                    && !(r["remote"]["id"].is_null() && r["attempts"].as_u64().unwrap_or(0) > 0),
            ),
            r["observedAt"].as_i64().unwrap_or(0),
            c.priority,
            c.identity.clone(),
            key,
        ));
    }
    queue.sort();
    let mut effects = 0;
    let mut publication_reads = 0;
    let mut checks = 0;
    let mut matched = 0;
    let mut events = Vec::new();
    for (_, _, _, identity, key) in queue {
        if checks == limit {
            break;
        }
        let c = &inv.candidates[&identity];
        if !operation_started(&state["records"][&key]) && slots == 0 {
            continue;
        }
        checks += 1;
        let live = match receiver.source(&identity) {
            Ok(Some(v))
                if entry_fingerprint(&v).ok().as_deref() == Some(c.fingerprint.as_str()) =>
            {
                true
            }
            Ok(_) => false,
            Err(_) => {
                // An unavailable read never means withdrawal. Retain every saved
                // source and operation and retry this original identity later.
                events.push(json!({"identity":identity,"status":"source_read_unavailable"}));
                state["nextAttemptAt"] = json!(clock + HOUR);
                journal.save(&state, BTreeMap::new())?;
                break;
            }
        };
        if !live {
            if state["records"][&key].is_null() {
                state["records"][&key] = new_record(c, &key, clock);
                journal.save(&state, original_files(c, &key))?;
            }
            let r = &mut state["records"][&key];
            r["liveSourceState"] = json!("missing_or_changed");
            r["observedAt"] = json!(clock);
            r["nextAttemptAt"] = json!(clock + HOUR);
            r["lastError"] = json!("live_source_missing_or_changed");
            journal.save(&state, BTreeMap::new())?;
            events.push(json!({"identity":identity,"status":"live_source_missing_or_changed"}));
            continue;
        }
        matched += 1;
        if state["records"][&key].is_null() {
            state["records"][&key] = new_record(c, &key, clock);
            journal.save(&state, original_files(c, &key))?;
        }
        let bytes = journal.artifact(&request_path(&key))?;
        ensure(
            bytes == c.request && sha(&bytes) == state["records"][&key]["requestSha256"],
            "saved original request differs",
        )?;
        let r = &mut state["records"][&key];
        r["liveSourceState"] = json!("current");
        if !observe_only {
            r["attempts"] = json!(r["attempts"].as_u64().unwrap_or(0) + 1);
            r["status"] = json!("sending");
        }
        r["observedAt"] = json!(clock);
        r["nextAttemptAt"] = json!(clock + HOUR);
        journal.save(&state, BTreeMap::new())?; // durable intent before any external write
        let recover = state["records"][&key]["remote"]["stage"].as_str() == Some("failed");
        let remote_id = state["records"][&key]["remote"]["id"]
            .as_str()
            .filter(|_| recover)
            .map(str::to_owned);
        let was_active = state["records"][&key]["attempts"].as_u64().unwrap_or(0) > 1
            || state["records"][&key]["remote"].is_object();
        if !was_active {
            slots = slots.saturating_sub(1);
        }
        let result = if observe_only {
            publication_reads += 1;
            receiver.publication(s(&state["records"][&key]["remote"]["id"]))
        } else {
            effects += 1;
            receiver.publish(
                s(&state["records"][&key]["idempotencyKey"]),
                &bytes,
                remote_id.as_deref(),
            )
        };
        let reply = match result {
            Ok(reply) => reply,
            Err(error) => {
                state["records"][&key]["status"] = json!("retry");
                let code = if observe_only {
                    "publication_read_unavailable"
                } else if matches!(error, Error::Uncertain(_)) {
                    "publication_result_unknown"
                } else {
                    "publication_preflight_unavailable"
                };
                state["records"][&key]["lastError"] = json!(code);
                state["nextAttemptAt"] = json!(clock + HOUR);
                journal.save(&state, BTreeMap::new())?;
                events.push(json!({"identity":identity,"status":code}));
                break;
            }
        };
        let path = format!("lean4human-sync/receipts/{}.json", sha(&reply.bytes));
        let mut files = BTreeMap::from([(path.clone(), reply.bytes.clone())]);
        let r = &mut state["records"][&key];
        r["receiptPath"] = json!(path);
        r["httpStatus"] = json!(reply.status);
        r["lastError"] = Value::Null;
        let accepted = match observe(r, &reply, c, subject) {
            Ok(v) => v,
            Err(_) => {
                r["status"] = json!("attention");
                r["lastError"] = json!("receiver_binding_mismatch");
                false
            }
        };
        if accepted {
            // Keep the last bound publication response available when a later
            // retry returns an unbound error body. The original bytes stay immutable.
            r["publicationReceiptPath"] = r["receiptPath"].clone();
        }
        if accepted && r["remote"]["stage"] == "ready" {
            let receipt: Value = serde_json::from_slice(&reply.bytes)?;
            match receiver.ready(&receipt, c) {
                Ok(evidence) => {
                    r["status"] = json!("ready");
                    r["nextAttemptAt"] = json!(clock + 24 * HOUR);
                    let path = format!("lean4human-sync/receipts/{}.json", digest(&evidence));
                    r["readyEvidencePath"] = json!(path);
                    files.insert(path, serde_json::to_vec(&sorted(&evidence))?);
                }
                Err(_) => {
                    r["status"] = json!("awaiting_public_readback");
                    r["lastError"] = json!("public_target_or_environment_unconfirmed");
                }
            }
        }
        if !accepted && r["status"] != "attention" {
            let permanent = [400, 404, 409, 413, 415, 422].contains(&reply.status);
            r["status"] = json!(if permanent { "attention" } else { "retry" });
            r["lastError"] = json!(if permanent {
                "publication_rejected"
            } else {
                "publication_result_unknown"
            });
        }
        // A 200 can acknowledge the permanent record while its provider work
        // failed. Retain the original ID, pause the whole batch, then recover
        // that ID before creating another topic.
        let receiver_failed = accepted && r["remote"]["stage"] == "failed";
        let pause = (receiver_failed && !observe_only)
            || reply.status == 429
            || reply.status >= 500
            || [401, 403].contains(&reply.status);
        if pause {
            state["nextAttemptAt"] = json!(reply.retry_at.unwrap_or(clock + HOUR).max(clock + 60));
        }
        journal.save(&state, files)?;
        events.push(json!({"identity":identity,"status":state["records"][&key]["status"],"problemId":state["records"][&key]["remote"]["problemId"],"receiver_stage":state["records"][&key]["remote"]["stage"],"receiver_step":state["records"][&key]["remote"]["provisioning"]["step"],"receiver_error":state["records"][&key]["remote"]["provisioning"]["errorCode"],"error":state["records"][&key]["lastError"]}));
        if pause {
            break;
        }
    }
    report["remote_mutations"] = json!(effects);
    report["publication_reads"] = json!(publication_reads);
    report["live_source_checks"] = json!(checks);
    report["live_sources_matched"] = json!(matched);
    report["live_sources_checked"] = json!(matched > 0);
    report["events"] = json!(events);
    report["records"] = summary(&state);
    Ok(report)
}
fn new_record(c: &Candidate, key: &str, clock: i64) -> Value {
    json!({"identity":c.identity,"idempotencyKey":uuid(key),"requestSha256":sha(&c.request),"packageSha256":c.package_sha256,"entryFingerprint":c.fingerprint,"catalogRevision":c.catalog_revision,
        "targetSha256":c.target_sha256,"environment":c.environment,"sourceState":"current","status":"pending",
        "createdAt":clock,"observedAt":0,"nextAttemptAt":0,"attempts":0})
}
fn summary(state: &Value) -> Value {
    let mut counts = BTreeMap::<String, usize>::new();
    let mut stages = BTreeMap::<String, usize>::new();
    let mut errors = BTreeMap::<String, usize>::new();
    let mut holds = 0;
    for r in state["records"]
        .as_object()
        .into_iter()
        .flat_map(|m| m.values())
    {
        // Historical journals also used accepted for failed provisioning.
        // Report their actual receiver stage without rewriting old evidence.
        let status = if r["remote"]["stage"] == "failed" && r["status"] == "accepted" {
            "receiver_failed"
        } else {
            s(&r["status"])
        };
        *counts.entry(status.into()).or_default() += 1;
        if let Some(stage) = r["remote"]["stage"].as_str() {
            *stages.entry(stage.into()).or_default() += 1;
        }
        if let Some(error) = r["remote"]["provisioning"]["errorCode"].as_str() {
            *errors.entry(error.into()).or_default() += 1;
        }
        if r["sourceState"] != "current" || r["liveSourceState"] == "missing_or_changed" {
            holds += 1;
        }
    }
    json!({"status_counts":counts,"receiver_stage_counts":stages,"receiver_error_counts":errors,"source_holds":holds})
}

fn configured_subject() -> Result<String> {
    std::env::var("MATHESIS_LEAN4HUMAN_SYNC_SUBJECT")
        .map_err(|_| Error::Dependency("configured Mathesis publisher subject required".into()))
}

pub fn reconcile(root: &Path, limit: usize, max_in_flight: usize) -> Result<Value> {
    ensure(
        std::env::var("MATHESIS_LEAN4HUMAN_AUTOMATION").as_deref() != Ok("enabled"),
        "legacy source-delivery automation must be disabled before enabling publication sync",
    )?;
    let subject = configured_subject()?;
    let mut receiver = Publisher::environment(&subject)?;
    let mut github = Github::environment()?;
    let mut ledger = SyncJournal::new(Ledger::new(&mut github, "production-state")?);
    reconcile_with(
        root,
        &subject,
        limit,
        max_in_flight,
        chrono::Utc::now().timestamp(),
        &mut ledger,
        &mut receiver,
    )
}

pub fn observe_existing(root: &Path, limit: usize, identity: Option<&str>) -> Result<Value> {
    let subject = configured_subject()?;
    let mut receiver = Publisher::environment(&subject)?;
    let mut github = Github::environment()?;
    let mut ledger = SyncJournal::observation(Ledger::new(&mut github, "production-state")?);
    reconcile_selected_with(
        root,
        &subject,
        limit,
        1,
        chrono::Utc::now().timestamp(),
        &mut ledger,
        &mut receiver,
        SyncMode::Observe(identity),
    )
}
