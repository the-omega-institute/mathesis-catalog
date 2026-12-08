//! Direct preparation of formalization targets for accepted papers.
//!
//! Per work, under `<state>/work/<work>/`:
//!
//! ```text
//! input -> produce [-> fix] -> check -> audit [-> repair -> check -> re-audit]
//!       -> result -> reading [-> reading fix] -> export (prepared-batch/<work>.json)
//! ```
//!
//! Each step leaves its own file and is skipped when that file exists, so an
//! interrupted run resumes without repeating admitted work. A per-work lock
//! keeps concurrent runs apart. The paper's author-confirmed claims
//! (`formalization/nodes.json`) are the coverage spine: every claim becomes a
//! target or is excluded with a reason. Model output is untrusted: quotes,
//! files and Lean shape are checked here, the Lean statement is elaborated by
//! the pinned check, an independent agent audits faithfulness, and the export
//! re-derives every byte span and digest from the source.
use crate::common::*;
use crate::paper_pipeline::whole::publication::lean_check;
use fs2::FileExt;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    sync::Mutex,
    time::Duration,
};

pub mod agent;
pub mod export;
pub mod template;
#[cfg(test)]
mod tests;
pub mod validate;

pub use agent::Backend;

const PRODUCER: &str = include_str!("direct/prompts/producer.md");
const AUDITOR: &str = include_str!("direct/prompts/auditor.md");
const READING: &str = include_str!("direct/prompts/reading.md");
pub const RESULT_SCHEMA: &str = "mathesis.direct-batch-result.v1";
const LEAN_SLOTS: usize = 3;
const TEXT_EXT: [&str; 14] = [
    "tex", "bib", "bbl", "sty", "cls", "py", "txt", "md", "json", "sage", "gp", "m", "csv", "lean",
];
const MAX_MEMBER: u64 = 2_000_000;

pub struct Config {
    /// Catalog checkout: `works.json`, `repositories.json`, `prepared-batch/`.
    pub catalog: PathBuf,
    /// Operations directory: `work/`, `papers/`, `lean-slots/`, `batch.log`.
    pub state: PathBuf,
    /// The shared registry's `index/paper-targets.json`.
    pub registry: PathBuf,
    /// Origin of the public paper repositories (`<origin>/<repository>`).
    pub papers_origin: String,
    pub workspace: PathBuf,
    pub harness: PathBuf,
    /// This binary, named in the agents' tool commands.
    pub exe: PathBuf,
    pub backend: Backend,
    pub agent_binary: PathBuf,
    pub producer: String,
    pub auditor: String,
    pub reader: String,
    pub budget: f64,
    pub repair: bool,
    pub redo: bool,
}

/// Indented like the batch files already on disk (one-space indent).
pub fn save(path: &Path, v: &Value) -> Result<()> {
    let mut out = Vec::new();
    let mut ser = serde_json::Serializer::with_formatter(
        &mut out,
        serde_json::ser::PrettyFormatter::with_indent(b" "),
    );
    serde::Serialize::serialize(v, &mut ser)?;
    out.push(b'\n');
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    atomic(path, &out)
}

pub fn log(cfg: &Config, work: &str, msg: &str) {
    let line = format!("{} {work}: {msg}", chrono::Local::now().format("%H:%M:%S"));
    println!("{line}");
    if let Ok(mut f) = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(cfg.state.join("batch.log"))
    {
        let _ = writeln!(f, "{line}");
    }
}

/// Accepted works by id, each with its mapped `repository`.
pub fn works(catalog: &Path) -> Result<BTreeMap<String, Value>> {
    let repos = read(&catalog.join("repositories.json"))?;
    let mut out = BTreeMap::new();
    for w in arr(&read(&catalog.join("works.json"))?["works"]) {
        let mut w = w.clone();
        let id = s(&w["work"]).to_owned();
        w["repository"] = repos[&id].clone();
        out.insert(id, w);
    }
    Ok(out)
}

/// Works whose bank is absent or bound to another version or archive than
/// the current edition: the backlog of an automatic run.
pub fn pending(catalog: &Path) -> Result<Vec<String>> {
    use crate::paper_pipeline::whole::publication::bank;
    let mut out = Vec::new();
    for (work, w) in works(catalog)? {
        let current = read(&catalog.join(bank::DIR).join(format!("{work}.json"))).is_ok_and(|b| {
            b["version"] == w["current_version"] && b["archive_sha256"] == w["source"]["sha256"]
        });
        if !current {
            out.push(work);
        }
    }
    Ok(out)
}

fn current_claims(catalog: &Path, work: &Value, repository: &Path) -> Result<Vec<Value>> {
    let path = catalog.join("nodes.json");
    let nodes = if path.is_file() {
        arr(&read(&path)?["nodes"])
            .iter()
            .filter(|n| n["work"] == work["work"] && n["version"] == work["current_version"])
            .cloned()
            .collect::<Vec<_>>()
    } else {
        // Local fixtures and legacy callers may have an explicitly versioned
        // repository inventory. Never fall back to another edition's root.
        let version = work["current_version"].as_u64().unwrap_or(0);
        arr(
            &read(&repository.join(format!("versions/v{version}/formalization/nodes.json")))?
                ["nodes"],
        )
        .to_vec()
    };
    Ok(nodes
        .iter()
        .map(|n| {
            json!({"claim":n["claim"],"label":n["label"],
        "statement":n["statement"],"macros":n["macros"],"identity":n["identity"]})
        })
        .collect())
}

pub fn work_dir(cfg: &Config, work: &str) -> Result<PathBuf> {
    safe_path(work)?;
    Ok(cfg.state.join("work").join(work))
}

/// The edition's source archive in a paper repository: at the root, or under
/// the current version (directly or in its `publication/`) for repositories
/// that keep only versioned copies. Its digest must be the edition's.
pub fn edition_archive(repo: &Path, w: &Value) -> Option<Vec<u8>> {
    let versioned = w["current_version"].as_u64().into_iter().flat_map(|v| {
        ["", "publication/"].map(|sub| repo.join(format!("versions/v{v}/{sub}source.archive")))
    });
    std::iter::once(repo.join("source.archive"))
        .chain(versioned)
        .filter_map(|p| fs::read(p).ok())
        .find(|b| sha(b) == s(&w["source"]["sha256"]))
}

/// The paper repository clone, replaced when its archive is not the edition
/// `works.json` names.
pub fn fetch(cfg: &Config, w: &Value) -> Result<PathBuf> {
    let repo = s(&w["repository"]);
    ensure(
        matches(r"^[A-Za-z0-9._-]+$", repo) && !repo.starts_with('.'),
        "work has no valid paper repository",
    )?;
    let dest = cfg.state.join("papers").join(repo);
    let current =
        |d: &Path| d.join("formalization/nodes.json").is_file() && edition_archive(d, w).is_some();
    if !current(&dest) {
        let _ = fs::remove_dir_all(&dest);
        fs::create_dir_all(cfg.state.join("papers"))?;
        let url = format!("{}/{repo}", cfg.papers_origin.trim_end_matches('/'));
        cmd(
            &[
                "git",
                "clone",
                "-q",
                "--depth",
                "1",
                &url,
                &dest.to_string_lossy(),
            ],
            None,
        )?;
        ensure(
            current(&dest),
            "paper repository lacks nodes.json or its archive differs from the edition",
        )?;
    }
    Ok(dest)
}

pub fn build_input(cfg: &Config, w: &Value, dir: &Path) -> Result<()> {
    let input = dir.join("input");
    if input.join("claims.json").exists() {
        return Ok(());
    }
    let src = fetch(cfg, w)?;
    let _ = fs::remove_dir_all(&input);
    fs::create_dir_all(input.join("manuscript"))?;
    let edition = src.join(format!("versions/v{}", w["current_version"]));
    let base = if edition.join("manuscript").is_dir() {
        edition.join("manuscript")
    } else {
        src.join("manuscript")
    };
    let archive = edition_archive(&src, w)
        .ok_or_else(|| Error::Invalid("current source archive missing".into()))?;
    let version = w["current_version"].as_u64().unwrap_or(0);
    let mut tex = false;
    let mut inventory = Vec::new();
    let mut gaps = Vec::new();
    let mut paths: Vec<_> = walkdir::WalkDir::new(&base)
        .follow_links(false)
        .into_iter()
        .collect::<std::result::Result<_, _>>()
        .map_err(|e| Error::Invalid(e.to_string()))?;
    paths.sort_by(|a, b| a.path().cmp(b.path()));
    for entry in paths {
        let ext = entry
            .path()
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        if entry.file_type().is_dir() {
            continue;
        }
        let rel = entry.path().strip_prefix(&base).expect("walked under base");
        let readable = entry.file_type().is_file()
            && TEXT_EXT.contains(&ext.as_str())
            && entry
                .metadata()
                .map_err(|e| Error::Invalid(e.to_string()))?
                .len()
                < MAX_MEMBER;
        if !readable {
            gaps.push(format!(
                "{} not read: unsupported, symlink or exceeds member limit",
                rel.display()
            ));
            inventory.push(json!({"path":rel.to_string_lossy(),"state":"not_read"}));
            continue;
        }
        let bytes = fs::read(entry.path())?;
        let source_path = entry
            .path()
            .strip_prefix(&src)
            .expect("member under source checkout");
        ensure(crate::source_members::published_member_matches(
            &archive, &source_path.to_string_lossy(), version, &sha(&bytes))?,
            format!("manuscript member {} differs from current published source; recover this edition before preparation", source_path.display()))?;
        if std::str::from_utf8(&bytes).is_err() {
            gaps.push(format!("{} not read: not UTF-8", rel.display()));
            inventory.push(
                json!({"path":rel.to_string_lossy(),"state":"not_read","sha256":sha(&bytes)}),
            );
            continue;
        }
        inventory.push(json!({"path":rel.to_string_lossy(),"state":"read","bytes":bytes.len(),"sha256":sha(&bytes)}));
        let target = input.join("manuscript").join(rel);
        fs::create_dir_all(target.parent().expect("member parent"))?;
        fs::copy(entry.path(), &target)?;
        tex |= ext == "tex";
    }
    ensure(tex, "no LaTeX manuscript member")?;
    save(
        &input.join("source-manifest.json"),
        &json!({"schema":"mathesis.preparation-source-manifest.v1",
        "work":w["work"],"version":w["current_version"],"members":inventory,"gaps":gaps}),
    )?;
    let claims = current_claims(&cfg.catalog, w, &src)?;
    let field = |k: &str| w.get(k).cloned().unwrap_or(Value::Null);
    save(
        &input.join("paper.json"),
        &json!({"work": field("work"), "title": field("title"), "authors": field("authors"),
            "abstract_text": field("abstract_text"), "kind": field("kind"), "doi": field("doi"),
            "current_version": field("current_version")}),
    )?;
    let existing: Vec<Value> = arr(&read(&cfg.registry)?)
        .iter()
        .filter(|t| t["work"] == w["work"])
        .map(|t| {
            json!({"target": t["id"], "kind": t.get("kind").cloned().unwrap_or(Value::Null),
            "source_location": t.get("source_location").cloned().unwrap_or(Value::Null),
            "admission": t.get("admission").cloned().unwrap_or(Value::Null),
            "target_url": t.get("target_url").cloned().unwrap_or(Value::Null)})
        })
        .collect();
    save(&input.join("existing.json"), &json!({"targets": existing}))?;
    // claims.json last: its presence marks a complete input.
    save(
        &input.join("claims.json"),
        &json!({"work": w["work"], "claims": claims}),
    )
}

/// The pinned statement check, at most `LEAN_SLOTS` concurrent elaborations
/// per operations directory (shared with the agents' tool).
pub fn leancheck(slots: &Path, workspace: &Path, harness: &Path, target: &Path) -> Result<Value> {
    fs::create_dir_all(slots)?;
    let files: Vec<fs::File> = (1..=LEAN_SLOTS)
        .map(|n| {
            fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(slots.join(format!("slot-{n}")))
        })
        .collect::<std::io::Result<_>>()?;
    let held = match files.iter().find(|f| f.try_lock_exclusive().is_ok()) {
        Some(f) => f,
        None => {
            let last = files.last().expect("slots");
            last.lock_exclusive()?;
            last
        }
    };
    let workspace = lean_check::workspace(workspace)?;
    let lean = fs::read_to_string(target)?;
    let target_sha256 = sha(lean.as_bytes());
    let statement = lean_check::Statement {
        key: lean_check::key(&target_sha256, &workspace.environment),
        target_sha256: target_sha256.clone(),
        lean,
        environment: workspace.environment.clone(),
    };
    let checked = lean_check::elaborate(&statement, &workspace, harness);
    let _ = FileExt::unlock(held);
    Ok(match checked? {
        lean_check::Checked::Passed(receipt) => json!({"state":"passed",
            "target_sha256":target_sha256,"environment":statement.environment,
            "closed_prop_guard":true,"checked_at":receipt["checked_at"]}),
        lean_check::Checked::Failed(log) => json!({"state":"failed",
            "target_sha256":target_sha256,"environment":statement.environment,"log":log}),
    })
}

/// Check every candidate's Lean file, reusing results for unchanged bytes.
pub fn check(cfg: &Config, dir: &Path) -> Result<Value> {
    let out = read(&dir.join("out/candidates.json"))?;
    let path = dir.join("out/checks.json");
    let old = if path.exists() {
        read(&path)?
    } else {
        json!({})
    };
    let mut res = serde_json::Map::new();
    let workspace = lean_check::workspace(&cfg.workspace)?;
    let checker_sha256 = sha(&fs::read(&cfg.harness)?);
    for cand in arr(&out["candidates"]) {
        let id = s(&cand["id"]).to_owned();
        let file = dir.join(s(&cand["lean_file"]));
        if s(&cand["lean_file"]).is_empty() || !file.is_file() {
            res.insert(id, json!({"state":"failed","log":"lean file absent"}));
            continue;
        }
        let digest = sha(&fs::read(&file)?);
        if old[&id]["target_sha256"] == digest.as_str()
            && old[&id]["environment"] == workspace.environment
            && old[&id]["checker_sha256"] == checker_sha256
        {
            res.insert(id.clone(), old[&id].clone());
            continue;
        }
        let mut checked = leancheck(
            &cfg.state.join("lean-slots"),
            &cfg.workspace,
            &cfg.harness,
            &file,
        )?;
        checked["checker_sha256"] = json!(checker_sha256);
        res.insert(id, checked);
    }
    let res = Value::Object(res);
    save(&path, &res)?;
    Ok(res)
}

fn summarize(dir: &Path, w: &Value) -> Result<Value> {
    let out = read(&dir.join("out/candidates.json"))?;
    let checks = read(&dir.join("out/checks.json"))?;
    let audit = read(&dir.join("out/audit.json"))?;
    let problems = validate::validate(dir)?;
    let verdicts: BTreeMap<&str, &Value> = arr(&audit["candidates"])
        .iter()
        .map(|a| (s(&a["id"]), a))
        .collect();
    let none = Value::Null;
    let mut rows = Vec::new();
    for cand in arr(&out["candidates"]) {
        let id = s(&cand["id"]);
        let a = verdicts.get(id).copied().unwrap_or(&none);
        let mechanical = problems.get(id).cloned().unwrap_or_default();
        let ready =
            checks[id]["state"] == "passed" && a["verdict"] == "matches" && mechanical.is_empty();
        let file = dir.join(s(&cand["lean_file"]));
        let lean = if file.is_file() {
            Value::String(fs::read_to_string(&file)?)
        } else {
            Value::Null
        };
        let blocking: Vec<Value> = arr(&a["issues"])
            .iter()
            .filter(|i| i["severity"] == "blocking")
            .cloned()
            .collect();
        rows.push(
            json!({"id": id, "title": cand["title"], "role": cand["role"],
            "claims": cand["claims"], "ready": ready, "lean_check": checks[id]["state"],
            "target_sha256": checks[id]["target_sha256"], "audit": a["verdict"],
            "blocking": blocking, "mechanical": mechanical, "lean": lean}),
        );
    }
    let usage = if dir.join("usage.json").exists() {
        read(&dir.join("usage.json"))?
    } else {
        json!([])
    };
    let result = json!({"schema": RESULT_SCHEMA, "work": w["work"], "repository": w["repository"],
        "version": w["current_version"], "candidates": rows,
        "excluded": out.get("excluded").cloned().unwrap_or(json!([])),
        "exclusion_audit": audit.get("exclusions").cloned().unwrap_or(json!([])),
        "omissions": audit.get("omissions").cloned().unwrap_or(json!([])),
        "coverage_problems": problems.get("_coverage").cloned().unwrap_or_default(),
        "usage": usage});
    save(&dir.join("result.json"), &result)?;
    Ok(result)
}

fn step<'a>(
    cfg: &Config,
    tag: &'a str,
    template: &str,
    extra: &str,
    model: &'a str,
    budget: f64,
    tools: bool,
) -> agent::Step<'a> {
    agent::Step {
        tag,
        prompt: agent::prompt(template, &cfg.exe) + extra,
        model,
        budget,
        tools,
    }
}

/// Whether the audit asks for a repair round: a candidate gap, a blocking
/// omission or an exclusion gap. Minor findings never trigger one.
pub fn needs_repair(audit: &Value) -> bool {
    arr(&audit["candidates"])
        .iter()
        .any(|a| a["verdict"] != "matches")
        || arr(&audit["omissions"])
            .iter()
            .any(|o| o["severity"] != "minor")
        || arr(&audit["exclusions"])
            .iter()
            .any(|e| e["verdict"] == "gap")
}

fn prepare(cfg: &Config, w: &Value, dir: &Path) -> Result<Value> {
    let work = s(&w["work"]);
    build_input(cfg, w, dir)?;
    let candidates = dir.join("out/candidates.json");
    if !candidates.exists() {
        log(cfg, work, "produce");
        fs::create_dir_all(dir.join("out/lean"))?;
        agent::run(
            cfg,
            dir,
            &step(
                cfg,
                "produce",
                PRODUCER,
                "",
                &cfg.producer,
                cfg.budget,
                true,
            ),
        )?;
    }
    ensure(candidates.exists(), "producer wrote no candidates.json")?;
    let problems = validate::validate(dir)?;
    if !problems.is_empty() && !dir.join("logs/fix.stdout.json").exists() {
        log(
            cfg,
            work,
            &format!("mechanical fix {:?}", problems.keys().collect::<Vec<_>>()),
        );
        let extra = format!(
            "\n\n## Correction round\n\nYour earlier output in `out/` failed these mechanical \
             checks; fix them in place (keep correct work) and re-check Lean:\n\n```json\n{}\n```\n",
            serde_json::to_string_pretty(&problems)?
        );
        agent::run(
            cfg,
            dir,
            &step(
                cfg,
                "fix",
                PRODUCER,
                &extra,
                &cfg.producer,
                cfg.budget / 2.0,
                true,
            ),
        )?;
    }
    log(cfg, work, "check");
    check(cfg, dir)?;
    let audit_path = dir.join("out/audit.json");
    if !audit_path.exists() {
        log(cfg, work, "audit");
        agent::run(
            cfg,
            dir,
            &step(cfg, "audit", AUDITOR, "", &cfg.auditor, cfg.budget, false),
        )?;
    }
    ensure(audit_path.exists(), "auditor wrote no audit.json")?;
    let audit = read(&audit_path)?;
    if cfg.repair && needs_repair(&audit) && !dir.join("logs/repair.stdout.json").exists() {
        let gaps = arr(&audit["candidates"])
            .iter()
            .filter(|a| a["verdict"] != "matches")
            .count();
        log(cfg, work, &format!("repair {gaps} gaps"));
        fs::copy(&audit_path, dir.join("out/audit-1.json"))?;
        let extra = "\n\n## Repair round\n\nAn independent auditor reviewed your output; its report \
            is `out/audit-1.json`. Fix every blocking issue, omission and exclusion gap in place where \
            the auditor is right (if you disagree, explain in `lean_notes`). Keep candidate ids \
            stable; re-check every changed Lean file.\n";
        agent::run(
            cfg,
            dir,
            &step(
                cfg,
                "repair",
                PRODUCER,
                extra,
                &cfg.producer,
                cfg.budget,
                true,
            ),
        )?;
        check(cfg, dir)?;
        fs::remove_file(&audit_path)?;
        log(cfg, work, "re-audit");
        let extra = "\n\nThis is a second, fresh audit after a repair round; ignore \
            `out/audit-1.json` until you have formed your own reading, then confirm its issues are \
            resolved.\n";
        agent::run(
            cfg,
            dir,
            &step(
                cfg,
                "audit-2",
                AUDITOR,
                extra,
                &cfg.auditor,
                cfg.budget,
                false,
            ),
        )?;
        ensure(audit_path.exists(), "re-auditor wrote no audit.json")?;
    }
    let result = summarize(dir, w)?;
    let ready = arr(&result["candidates"])
        .iter()
        .filter(|c| c["ready"] == true)
        .count();
    log(
        cfg,
        work,
        &format!(
            "done ready={ready}/{} excluded={}",
            arr(&result["candidates"]).len(),
            arr(&result["excluded"]).len()
        ),
    );
    Ok(result)
}

fn read_step(cfg: &Config, w: &Value, dir: &Path) -> Result<Vec<String>> {
    let work = s(&w["work"]);
    let path = dir.join("out/reading.json");
    if !path.exists() {
        log(cfg, work, "reading");
        agent::run(
            cfg,
            dir,
            &step(cfg, "reading", READING, "", &cfg.reader, 6.0, false),
        )?;
    }
    let check = |dir: &Path| -> Result<Vec<String>> {
        if path.exists() {
            validate::validate_reading(dir)
        } else {
            Ok(vec!["no reading.json".into()])
        }
    };
    let mut problems = check(dir)?;
    if !problems.is_empty() && !dir.join("logs/reading-fix.stdout.json").exists() {
        log(
            cfg,
            work,
            &format!("reading fix {:?}", &problems[..problems.len().min(3)]),
        );
        let extra = format!(
            "\n\nYour `out/reading.json` failed these checks; fix it in place:\n{}\n",
            problems.join("\n")
        );
        agent::run(
            cfg,
            dir,
            &step(cfg, "reading-fix", READING, &extra, &cfg.reader, 4.0, false),
        )?;
        problems = check(dir)?;
    }
    save(
        &dir.join("reading-check.json"),
        &json!({"problems": problems}),
    )?;
    log(
        cfg,
        work,
        if problems.is_empty() {
            "reading ok"
        } else {
            "reading FAILED"
        },
    );
    Ok(problems)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Prepare,
    Reading,
    Export,
}

impl Stage {
    pub fn parse(list: &str) -> Result<Vec<Self>> {
        list.split(',')
            .map(|s| match s {
                "prepare" => Ok(Self::Prepare),
                "reading" => Ok(Self::Reading),
                "export" => Ok(Self::Export),
                _ => Err(Error::Invalid(
                    "--stages lists prepare, reading, export".into(),
                )),
            })
            .collect()
    }
}

/// Run the requested stages for one work under its lock. Errors are recorded
/// in `error.json` and returned; the next run resumes from the saved files.
/// Prepared state for an older accepted version is kept, never reused: the
/// work directory moves under `superseded/` and the current version starts
/// afresh.
fn supersede_stale(cfg: &Config, w: &Value, dir: &Path) -> Result<()> {
    let Ok(paper) = read(&dir.join("input/paper.json")) else {
        return Ok(());
    };
    if paper["current_version"] == w["current_version"] {
        return Ok(());
    }
    let dest = cfg.state.join("superseded").join(format!(
        "{}-v{}-{}",
        s(&w["work"]),
        paper["current_version"],
        now().replace(':', "")
    ));
    fs::create_dir_all(cfg.state.join("superseded"))?;
    fs::rename(dir, &dest)?;
    log(
        cfg,
        s(&w["work"]),
        &format!(
            "version changed; previous preparation kept at {}",
            dest.display()
        ),
    );
    Ok(())
}

fn bind_execution_contract(cfg: &Config, w: &Value, dir: &Path) -> Result<()> {
    let path = dir.join("execution-contract.json");
    let contract = json!({"schema":"mathesis.preparation-execution.v1",
        "source_contract":"mathesis.current-archive-and-catalog-claims.v1",
        "work":w["work"],"version":w["current_version"],"archive_sha256":w["source"]["sha256"],
        "template":template::SCHEMA,"producer_sha256":sha(PRODUCER.as_bytes()),
        "auditor_sha256":sha(AUDITOR.as_bytes()),"reader_sha256":sha(READING.as_bytes()),
        "formats_sha256":sha(format!("{}{}{}",template::render_candidates(),template::render_audit(),template::render_reading()).as_bytes()),
        "workspace":lean_check::workspace(&cfg.workspace)?.environment,
        "backend":format!("{:?}",cfg.backend),
        "models":{"producer":cfg.producer,"auditor":cfg.auditor,"reader":cfg.reader}});
    if path.exists() {
        ensure(read(&path)? == contract,
            "saved preparation uses another source, prompt or environment; retain it and explicitly prepare a new execution")?;
    } else if dir.join("result.json").exists() || dir.join("out/candidates.json").exists() {
        // Historical work did not pin prompts. Do not assign today's identity
        // retrospectively or repeat its paid operations automatically.
        return Err(Error::Conflict("legacy preparation has no execution contract; export its original evidence or use a fresh state directory".into()));
    } else {
        save(&path, &contract)?;
    }
    Ok(())
}

pub fn run_work(cfg: &Config, w: &Value, stages: &[Stage]) -> Result<Value> {
    let work = s(&w["work"]).to_owned();
    let dir = work_dir(cfg, &work)?;
    if stages.contains(&Stage::Prepare) {
        supersede_stale(cfg, w, &dir)?;
    }
    fs::create_dir_all(&dir)?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join(".lock"))?;
    if lock.try_lock_exclusive().is_err() {
        return Err(Error::Conflict(format!(
            "{work} is being prepared by another run"
        )));
    }
    let outcome = (|| -> Result<Value> {
        let mut report = json!({"work": work});
        if stages.contains(&Stage::Prepare) {
            bind_execution_contract(cfg, w, &dir)?;
            if cfg.redo {
                let _ = fs::remove_file(dir.join("result.json"));
            }
            let result = if dir.join("result.json").exists() {
                read(&dir.join("result.json"))?
            } else {
                prepare(cfg, w, &dir)?
            };
            report["ready"] = json!(arr(&result["candidates"])
                .iter()
                .filter(|c| c["ready"] == true)
                .count());
            report["candidates"] = json!(arr(&result["candidates"]).len());
        }
        if stages.contains(&Stage::Reading) && dir.join("result.json").exists() {
            report["reading_problems"] = json!(read_step(cfg, w, &dir)?);
        }
        if stages.contains(&Stage::Export) {
            report["export"] = export::export(cfg, w, &dir)?;
        }
        Ok(report)
    })();
    if let Err(e) = &outcome {
        log(cfg, &work, &format!("ERROR {e}"));
        save(
            &dir.join("error.json"),
            &json!({"error": e.to_string(), "at": now()}),
        )?;
    } else {
        let _ = fs::remove_file(dir.join("error.json"));
    }
    let _ = FileExt::unlock(&lock);
    outcome
}

/// Run works on `parallel` threads; one work's failure never stops the rest.
pub fn batch(cfg: &Config, names: &[String], stages: &[Stage], parallel: usize) -> Result<Value> {
    let all = works(&cfg.catalog)?;
    for n in names {
        ensure(all.contains_key(n), format!("unknown work {n}"))?;
    }
    fs::create_dir_all(&cfg.state)?;
    if stages.contains(&Stage::Prepare) && !names.is_empty() {
        // A cold Mathlib build would refuse every statement at the deadline.
        lean_check::canary(&lean_check::workspace(&cfg.workspace)?, &cfg.harness)?;
    }
    let queue = Mutex::new(names.iter());
    let reports = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..parallel.max(1) {
            scope.spawn(|| loop {
                let next = queue.lock().expect("queue").next();
                let Some(name) = next else { break };
                let row = match run_work(cfg, &all[name], stages) {
                    Ok(r) => r,
                    Err(e) => json!({"work": name, "error": e.to_string()}),
                };
                reports.lock().expect("reports").push(row);
            });
        }
    });
    let mut reports = reports.into_inner().expect("reports");
    reports.sort_by(|a, b| s(&a["work"]).cmp(s(&b["work"])));
    Ok(json!({"works": reports}))
}
