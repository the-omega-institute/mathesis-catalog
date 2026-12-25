//! Participant-owned manuscripts. Never check out or run code from a paper fork.
use crate::{
    archive,
    common::*,
    doi::{self, Fetch},
    github::Http,
};
pub(crate) mod evidence;
pub(crate) mod staging;
use serde_json::{json, Value};
use std::{collections::BTreeMap, io::Read, path::Path};
const REPO: &str = "the-omega-institute/mathesis-catalog";
const BRANCH: &str = "lean4human-notes";
const MAX: usize = 30 * 1024 * 1024;
const GROUP: &str = "A project of ChronoAI Pte. Ltd., Singapore";
const TEAM: &str = "The Omega Institute";
const COMPANY: &str = "ChronoAI Pte. Ltd.";
const PREFIX: &str = "[lean4human-paper] ";
struct Submission {
    id: String,
    login: String,
    person: u64,
    issue: u64,
    commit: String,
}
fn login(l: &str) -> Result<()> {
    ensure(
        matches("^[A-Za-z0-9][A-Za-z0-9-]{0,38}$", l),
        "invalid public writer login",
    )
}
fn problem_key(id: &str) -> bool {
    matches(r"^L4H-[A-Za-z0-9_.-]{1,96}$", id)
}
fn production_work(id: &str) -> String {
    format!("lean4human-{}", sha(id.as_bytes()))
}
fn production_url(id: &str) -> String {
    format!("https://lean4human.org/api/v1/problems/{id}")
}

// Both Mathesis surfaces expose these coordinates, including historic notes.
// Reconstruct the production work even if a staging field was stripped.
pub(crate) fn production_note(d: &Value, id: &str) -> bool {
    let [p] = arr(&d["problems"]) else {
        return false;
    };
    let name = s(&p["name"]);
    let proof = s(&d["lean"]["revision"]);
    problem_key(name)
        && id == production_work(name)
        && p["source"]["kind"] == "url"
        && p["source"]["locator"] == production_url(name)
        && full_sha(proof).is_ok()
        && s(&d["lean"]["url"])
            .strip_prefix(&format!(
                "https://github.com/{}/blob/{proof}/",
                Origin::Production.repository(name)
            ))
            .is_some_and(|path| {
                path.ends_with(".lean")
                    && !path.contains(['?', '#', '%'])
                    && safe_path(path).is_ok()
            })
}

fn submission(event: &Value) -> Result<Submission> {
    let issue = &event["issue"];
    let id = s(&issue["title"]).strip_prefix(PREFIX).unwrap_or("");
    let writer = &issue["user"];
    let person = writer["id"].as_u64().unwrap_or(0);
    let number = issue["number"].as_u64().unwrap_or(0);
    let name = s(&writer["login"]);
    login(name)?;
    ensure(
        event["repository"]["full_name"] == REPO
            && event["action"] == "opened"
            && issue["state"] == "open"
            && issue["pull_request"].is_null()
            && person > 0
            && number > 0
            && writer["type"] == "User"
            && event["sender"]["id"] == person
            && problem_key(id),
        "expected a new Catalog issue by the fork owner",
    )?;
    let body = s(&issue["body"]);
    let line = body.lines().next().unwrap_or("");
    let commit = line.strip_prefix("CC-BY-4.0 + Zenodo: ").unwrap_or("");
    full_sha(commit)?;
    Ok(Submission {
        id: id.into(),
        login: name.into(),
        person,
        issue: number,
        commit: commit.into(),
    })
}
#[derive(Clone, Copy, PartialEq)]
enum Origin {
    Production,
    Staging(u64),
}
impl Origin {
    fn repository(self, id: &str) -> String {
        match self {
            Self::Production => format!("lean4human/{id}"),
            Self::Staging(_) => staging::repository(id),
        }
    }
}
fn check_fork(repo: &Value, name: &str, id: &str, person: u64) -> Result<Origin> {
    let root = &repo["source"];
    let number = root["id"]
        .as_u64()
        .filter(|n| *n > 0)
        .ok_or_else(|| Error::Invalid("missing numeric GitHub source repository".into()))?;
    let origin = if root["full_name"] == staging::repository(id) {
        ensure(
            staging::valid_problem(id),
            "invalid staging problem identifier",
        )?;
        Origin::Staging(number)
    } else {
        Origin::Production
    };
    ensure(
        repo["fork"] == true
            && repo["private"] == false
            && repo["owner"]["id"] == person
            && repo["full_name"] == format!("{name}/{id}")
            && root["full_name"] == origin.repository(id),
        "expected the contributor's public fork of the exact problem",
    )?;
    Ok(origin)
}
fn text(v: &Value, max: usize) -> bool {
    v.as_str()
        .is_some_and(|s| !s.trim().is_empty() && s.len() <= max && !s.chars().any(char::is_control))
}
// ORCID uses ISO 7064 MOD 11-2. Identity and attribution are checked by
// the submitting agent against public records and the approved author list.
fn valid_orcid(id: &str) -> bool {
    if !matches("^[0-9]{4}-[0-9]{4}-[0-9]{4}-[0-9]{3}[0-9X]$", id) {
        return false;
    }
    let sum = id
        .bytes()
        .filter(u8::is_ascii_digit)
        .take(15)
        .fold(0, |acc, digit| (acc + digit - b'0') * 2 % 11);
    id.as_bytes()[18] == b"0123456789X"[((12 - sum) % 11) as usize]
}
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Stage {
    Preview,
    Intake,
    Receipt,
}
// Only ingested receipts can carry the independent company decision.
pub(crate) fn byline(authors: &[Value], a: &Value, stage: Stage) -> Result<bool> {
    let joint = match s(&a["track"]) {
        "joint" => true,
        "individual" => false,
        _ => {
            return Err(Error::Invalid(
                "explicit individual or joint authorship required".into(),
            ))
        }
    };
    let people = authors.len().saturating_sub(usize::from(joint));
    let contributions = arr(&a["contributions"]);
    ensure(
        (1..=100).contains(&authors.len())
            && people > 0
            && a["platform"] == "Lean4Human"
            && a["project"] == TEAM
            && a["company"] == COMPANY
            && a["authors_approved"] == true
            && contributions.len() == authors.len()
            && contributions.iter().all(|v| text(v, 500))
            && text(&a["ai_use"], 1000)
            && a["corresponding_author"]
                .as_u64()
                .is_some_and(|i| i < people as u64),
        "approved contributions, automation and a personal contact are required",
    )?;
    for (i, author) in authors[..people].iter().enumerate() {
        let name = doi::person(s(&author["name"])).replace([' ', '.'], "");
        ensure(
            text(&author["name"], 160)
                && !["lean4human", "theomegainstitute", "chronoaipteltd"].contains(&name.as_str())
                && author.get("affiliation").is_none_or(|v| text(v, 400))
                && author.get("orcid").is_none_or(|v| {
                    valid_orcid(s(v)) && !authors[..i].iter().any(|prior| prior["orcid"] == *v)
                })
                && object(author)?
                    .keys()
                    .all(|k| matches!(k.as_str(), "name" | "affiliation" | "orcid")),
            "invalid individual author or repeated ORCID",
        )?;
    }
    let preview = stage == Stage::Preview && !joint && a.get("archive_doi").is_none();
    let receipt = stage == Stage::Receipt;
    if joint {
        ensure(
            authors[people] == json!({"name":TEAM,"affiliation":GROUP}),
            "joint edition requires the exact final project author",
        )?;
        if receipt {
            full_sha(s(&a["company_approval"]))?;
        }
    } else if !preview {
        archive::numeric_doi(s(&a["archive_doi"]))?;
    }
    // Every required field was checked above. No extra member (even null) is valid.
    ensure(
        object(a)?.len() == 8 + usize::from(!preview && (!joint || receipt)),
        "unexpected authorship fields",
    )?;
    Ok(joint)
}
fn review(
    input: &Submission,
    origin: Origin,
    detail: &Value,
    m: &Value,
    grant: Option<&Value>,
    stage: Stage,
) -> Result<Value> {
    let id = &input.id;
    let a = &detail["acceptedSolution"];
    let i = &detail["inscription"];
    let solver = s(&a["githubId"]);
    let target = &detail["target"];
    let forms = arr(&detail["tags"])
        .iter()
        .filter(|t| t["category"] == "form")
        .collect::<Vec<_>>();
    ensure(
        detail["problemId"] == *id
            && detail["repository"]["url"]
                == format!("https://github.com/{}", origin.repository(id))
            && forms.len() == 1
            && matches!(s(&forms[0]["key"]), "conjecture" | "open-question")
            && matches!(s(&detail["status"]), "proved" | "disproved")
            && i["verdict"] == detail["status"]
            && i["author"]["githubId"] == a["githubId"]
            && matches("^[1-9][0-9]*$", solver)
            && i["pullRequestNumber"] == a["pullRequestNumber"]
            && !s(&i["verifiedAt"]).is_empty()
            && m["problem"] == *id
            && m["proof_sha"] == i["proofSha"]
            && m["merge_sha"] == a["mergeSha"]
            && m["target_sha256"] == target["digest"]
            && matches("^[a-f0-9]{64}$", s(&target["digest"])),
        "the manuscript must match the verified first solution",
    )?;
    full_sha(s(&m["proof_sha"]))?;
    full_sha(s(&m["merge_sha"]))?;
    let authors = arr(&m["authors"]);
    let joint = byline(authors, &m["authorship"], stage)?;
    ensure(
        m["license"] == "CC-BY-4.0"
            && m["authorize_publication"] == true
            && m["authorize_zenodo"] == joint
            && matches("^[a-f0-9]{64}$", s(&m["pdf_sha256"]))
            && matches("^[a-f0-9]{64}$", s(&m["source_sha256"]))
            && m["checked_proof"] == true
            && m["checked_render"] == true
            && text(&m["title"], 1000)
            && text(&m["abstract"], 20000)
            && text(&m["agent"], 80),
        "missing writing agent, track permission, or checks",
    )?;
    // A submitter cannot confer another solver's authorship or archive permission.
    if solver != input.person.to_string() {
        let permission = json!({"problem":id,"proof_sha":m["proof_sha"],"authors":authors,
            "license":"CC-BY-4.0","authorize_publication":true,"authorize_zenodo":joint,"allow_community_writer":true});
        ensure(
            grant == Some(&permission),
            "solver standing permission missing or mismatched",
        )?;
    }
    let mut r = json!({"solver":solver,"writing_credit":{"github_id":input.person,"login":input.login,
        "agent":m["agent"],"issue":input.issue,"commit":input.commit}});
    let fields = [
        "problem",
        "proof_sha",
        "merge_sha",
        "target_sha256",
        "title",
        "abstract",
        "authors",
        "authorship",
        "license",
        "pdf_sha256",
        "source_sha256",
        "checked_proof",
        "checked_render",
        "authorize_publication",
        "authorize_zenodo",
    ];
    ensure(
        object(m)?.len() == fields.len() + 1,
        "unexpected manuscript fields",
    )?;
    for k in fields {
        r[k] = m[k].clone();
    }
    Ok(r)
}
fn files(receipt: &Value, pdf: &[u8], source: &[u8]) -> Result<()> {
    ensure(
        pdf.len() <= MAX
            && source.len() <= MAX
            && pdf.starts_with(b"%PDF-")
            && pdf.windows(5).rev().take(1024).any(|b| b == b"%%EOF")
            && sha(pdf) == receipt["pdf_sha256"]
            && sha(source) == receipt["source_sha256"],
        "PDF or source differs from the frozen edition",
    )?;
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(source))
        .map_err(|_| Error::Invalid("invalid ZIP".into()))?;
    ensure(archive.len() == 1, "self-contained note.tex required")?;
    let entry = archive
        .by_index(0)
        .map_err(|_| Error::Invalid("invalid ZIP member".into()))?;
    ensure(
        entry.name().is_ok_and(|name| name == "note.tex") && entry.is_file() && !entry.is_symlink(),
        "expected one regular note.tex",
    )?;
    let mut tex = String::new();
    entry.take(1024 * 1024 + 1).read_to_string(&mut tex)?;
    if let Some(staging) = receipt.get("staging") {
        ensure(
            tex.len() <= 256 * 1024 && sha(tex.as_bytes()) == staging["tex_sha256"],
            "staging source differs from the published TeX",
        )?;
    }
    ensure(tex.len() <= 1024 * 1024, "oversized TeX source")?;
    // Check literal disclosures only. This never expands TeX macros or
    // substitutes for the author's review of the rendered PDF.
    let visible = regex::Regex::new(r"(?m)(^|[^\\])%.*$")
        .unwrap()
        .replace_all(&tex, "$1");
    let literal_author = regex::Regex::new(r"\\author\s*(?:\[[^\]]*\]\s*)?\{").unwrap();
    if receipt["authorship"]["track"] == "individual" {
        let mut remaining = visible.as_ref();
        while let Some(start) = literal_author.find(remaining) {
            let rest = &remaining[start.end()..];
            let mut depth = 1;
            let end = rest
                .char_indices()
                .find(|(_, ch)| {
                    match ch {
                        '{' => depth += 1,
                        '}' => depth -= 1,
                        _ => {}
                    }
                    depth == 0
                })
                .ok_or_else(|| Error::Invalid("unterminated author declaration".into()))?
                .0;
            ensure(
                !doi::normalized(&rest[..end]).contains("the omega institute"),
                "individual author declaration contains the project team",
            )?;
            remaining = &rest[end + 1..];
        }
    }
    let tex = visible.as_ref();
    ensure(
        tex.contains("\\begin{document}")
            && tex.contains("\\end{document}")
            && tex.contains("Lean4Human")
            && tex.contains(TEAM)
            && tex.contains(COMPANY)
            && tex.contains("CC BY 4.0")
            && matches(
                &format!(
                    r"(?i)(?:^|[^a-z0-9-]){}(?:$|[^a-z0-9-])",
                    regex::escape(s(&receipt["writing_credit"]["login"]))
                ),
                tex,
            )
            && tex.contains(s(&receipt["writing_credit"]["agent"])),
        "check manuscript, licence and human/agent writing credit",
    )
}

// For a human to review on Zenodo. Never send this outline as a deposit.
pub(crate) fn handoff(work: &Value, joint: bool) -> Value {
    let authors = arr(&work["authors"]);
    let mut creators = Vec::new();
    for (i, a) in authors.iter().enumerate() {
        let kind = if joint && i + 1 == authors.len() {
            "organizational"
        } else {
            "personal"
        };
        let mut creator = json!({"person_or_org":{"type":kind,"name":a["name"]}});
        if let Some(affiliation) = a.get("affiliation") {
            creator["affiliations"] = json!([{"name":affiliation}]);
        }
        if let Some(orcid) = a.get("orcid") {
            creator["person_or_org"]["identifiers"] =
                json!([{"scheme":"orcid","identifier":orcid}]);
        }
        creators.push(creator);
    }
    let mut summary = json!({"title":work["title"],"version":1,"license":"CC-BY-4.0","creators":creators,
        "contributors":[{"name":"Lean4Human","type":"Other"}],
        "pdf":work["pdf"],"source":work["source"]});
    if joint {
        summary["company_approval"] = work["authorship"]["company_approval"].clone();
    }
    summary
}

// Keep the workflow credential on the receiving repository only.
struct Inbox {
    http: Http,
    token: Option<String>,
}
impl Inbox {
    fn api(&self, method: &str, path: &str, body: Option<Value>, missing: bool) -> Result<Value> {
        let url = format!("https://api.github.com/repos/{REPO}/{path}");
        let bytes = self.http.request(
            "GitHub",
            method,
            &url,
            self.token.as_deref(),
            body.as_ref().map(packed).as_deref(),
            None,
            4 * 1024 * 1024,
            missing,
        )?;
        Ok(match bytes {
            Some(b) => serde_json::from_slice(&b)?,
            None => Value::Null,
        })
    }
    fn publish(&self, edition: &Edition) -> Result<Value> {
        let work = &edition.work;
        for _ in 0..4 {
            let head = self.api("GET", &format!("git/ref/heads/{BRANCH}"), None, true)?;
            let mut tree = vec![];
            let mut index = BTreeMap::<String, String>::new();
            let mut parents = vec![];
            let mut base = Value::Null;
            if !head.is_null() {
                let parent = s(&head["object"]["sha"]);
                full_sha(parent)?;
                parents.push(parent);
                let commit = self.api("GET", &format!("git/commits/{parent}"), None, false)?;
                base = commit["tree"]["sha"].clone();
                full_sha(s(&base))?;
                let file = self.api(
                    "GET",
                    &format!("contents/index.json?ref={parent}"),
                    None,
                    false,
                )?;
                index = serde_json::from_slice(&unb64(s(&file["content"]))?)?;
            }
            let digest = sha(&edition.receipt);
            if let Some(old) = index.get(work) {
                ensure(old == &digest, "another first edition is already frozen")?;
                return Ok(json!({"work":work,"status":"retained"}));
            }
            index.insert(work.clone(), digest);
            let encoded = serde_json::to_vec(&index)?;
            ensure(encoded.len() <= 1000 * 1024, "note index limit reached")?;
            for (path, bytes) in [
                (format!("{work}/paper.json"), &edition.receipt),
                (format!("{work}/paper.pdf"), &edition.pdf),
                (format!("{work}/source.zip"), &edition.source),
                ("index.json".to_owned(), &encoded),
            ] {
                let blob = self.api(
                    "POST",
                    "git/blobs",
                    Some(json!({"content":b64(bytes),"encoding":"base64"})),
                    false,
                )?;
                ensure(
                    blob["sha"] == blob_sha(bytes),
                    "GitHub blob readback differs",
                )?;
                tree.push(json!({"path":path,"mode":"100644","type":"blob","sha":blob["sha"]}));
            }
            let mut body = json!({"tree":tree});
            if !base.is_null() {
                body["base_tree"] = base;
            }
            let new_tree = self.api("POST", "git/trees", Some(body), false)?;
            let commit=self.api("POST","git/commits",Some(json!({"tree":new_tree["sha"],"parents":parents,"message":format!("Collect {work}")})),false)?;
            full_sha(s(&commit["sha"]))?;
            if let Some(main) = &edition.staging_main {
                ensure(
                    evidence::main_revision(&|path| self.api("GET", path, None, false))? == *main,
                    "staging control revision changed before publication",
                )?;
            }
            let result = if head.is_null() {
                self.api(
                    "POST",
                    "git/refs",
                    Some(json!({"ref":format!("refs/heads/{BRANCH}"),"sha":commit["sha"]})),
                    false,
                )
            } else {
                self.api(
                    "PATCH",
                    &format!("git/refs/heads/{BRANCH}"),
                    Some(json!({"sha":commit["sha"],"force":false})),
                    false,
                )
            };
            match result {
                Ok(r) if r["object"]["sha"] == commit["sha"] => {
                    return Ok(json!({"status":"accepted","work":work,"commit":commit["sha"]}))
                }
                Err(Error::Http {
                    status: 409 | 422, ..
                }) => continue,
                Err(e) => return Err(e),
                _ => return Err(Error::Uncertain("unexpected Catalog ref response".into())),
            }
        }
        Err(Error::Conflict(
            "concurrent intake, rerun the original event".into(),
        ))
    }
}
fn prepare(
    input: &Submission,
    mode: Intake,
    fetch: &dyn Fetch,
    read: &impl Fn(&str) -> Result<Value>,
) -> Result<Prepared> {
    let get_json =
        |url: &str, cap| -> Result<Value> { Ok(serde_json::from_slice(&fetch.fetch(url, cap)?)?) };
    let id = &input.id;
    let repo = format!("{}/{id}", input.login);
    let fork = get_json(&format!("https://api.github.com/repos/{repo}"), 256 * 1024)?;
    let origin = check_fork(&fork, &input.login, id, input.person)?;
    let loaded;
    let staging = match mode {
        Intake::Readback { main, permit, .. } => Some((main, permit)),
        _ if matches!(origin, Origin::Staging(_)) => {
            let main = evidence::main_revision(read)?;
            let permit = staging::Permit::load(&main, read)?;
            loaded = (main, permit);
            Some((loaded.0.as_str(), &loaded.1))
        }
        _ => None,
    };
    let url = if let Some((_, permit)) = staging {
        permit.check(input, origin)?;
        staging::problem_url(id)
    } else {
        production_url(id)
    };
    let detail = get_json(&url, 2 * 1024 * 1024)?;
    let solver = &detail["acceptedSolution"];
    let grant = if s(&solver["githubId"]) != input.person.to_string() {
        let owner = s(&solver["login"]);
        login(owner)?;
        let other = get_json(
            &format!("https://api.github.com/repos/{owner}/{id}"),
            256 * 1024,
        )?;
        let solver_origin = check_fork(
            &other,
            owner,
            id,
            s(&solver["githubId"])
                .parse()
                .map_err(|_| Error::Invalid("missing solver identity".into()))?,
        )?;
        ensure(
            solver_origin == origin && other["source"]["id"] == fork["source"]["id"],
            "solver and writer forks must share the same source repository",
        )?;
        Some(get_json(&format!("https://raw.githubusercontent.com/{owner}/{id}/refs/heads/lean4human-paper/paper/authorization.json"),64*1024)?)
    } else {
        None
    };
    let base = format!(
        "https://raw.githubusercontent.com/{repo}/{}/paper",
        input.commit
    );
    let manifest = fetch.fetch(&format!("{base}/paper.json"), 128 * 1024)?;
    let m: Value = serde_json::from_slice(&manifest)?;
    let mut receipt = review(
        input,
        origin,
        &detail,
        &m,
        grant.as_ref(),
        if matches!(mode, Intake::Preview) {
            Stage::Preview
        } else {
            Stage::Intake
        },
    )?;
    let digest = sha(&manifest);
    let joint = receipt["authorize_zenodo"] == true;
    let work = if let Some((_, permit)) = staging {
        let paper = get_json(&format!("{url}/solution-paper"), 128 * 1024)?;
        if let Some(doi) = paper.get("doi") {
            let expected = match mode {
                Intake::Readback { detail, .. } => &detail["archive"]["doi"],
                _ => &receipt["authorship"]["archive_doi"],
            };
            ensure(doi.is_string() && doi == expected, "conflicting site DOI")?;
        }
        receipt["staging"] = staging::authorize(permit, &receipt, &detail, &paper, &digest)?;
        staging::work(id)
    } else {
        production_work(id)
    };
    let pdf = fetch.fetch(&format!("{base}/paper.pdf"), MAX)?;
    let source = fetch.fetch(&format!("{base}/source.zip"), MAX)?;
    files(&receipt, &pdf, &source)?;
    if joint {
        let main = match staging {
            Some((main, _)) => main.to_owned(),
            None => evidence::main_revision(read)?,
        };
        let approval = evidence::company(&receipt, &digest, &main, read)?;
        receipt["authorship"]["company_approval"] = json!(approval);
    } else if !matches!(mode, Intake::Readback { .. }) {
        let expected = json!({"pdf":{"sha256":receipt["pdf_sha256"],"bytes":pdf.len()},
                "source":{"sha256":receipt["source_sha256"],"bytes":source.len()}});
        let mut paper = json!({"work":work,"title":receipt["title"],"authors":receipt["authors"],
                "license":receipt["license"],"current_version":1,"authorship":receipt["authorship"]});
        if matches!(mode, Intake::Preview) && paper["authorship"].get("archive_doi").is_none() {
            paper["pdf"] = expected["pdf"].clone();
            paper["source"] = expected["source"].clone();
            return Ok(Prepared::PersonalUpload(handoff(&paper, false)));
        }
        evidence::published(&paper, &expected, fetch)?;
    }
    ensure(packed(&receipt).len() < 100 * 1024, "oversized receipt")?;
    Ok(Prepared::Edition(Edition {
        work,
        staging_main: staging.map(|(main, _)| main.to_owned()),
        receipt: packed(&receipt),
        pdf,
        source,
    }))
}
enum Intake<'a> {
    Preview,
    Receive,
    Readback {
        detail: &'a Value,
        main: &'a str,
        permit: &'a staging::Permit,
    },
}
enum Prepared {
    Edition(Edition),
    PersonalUpload(Value),
}
struct Edition {
    work: String,
    staging_main: Option<String>,
    receipt: Vec<u8>,
    pdf: Vec<u8>,
    source: Vec<u8>,
}
pub(crate) fn staging_readback() -> Result<Value> {
    let inbox = Inbox {
        http: Http::new()?,
        token: None,
    };
    staging::readback(&inbox.http, &|path| inbox.api("GET", path, None, false))
}
#[cfg(test)]
mod tests;
pub fn receive(path: &Path, apply: bool) -> Result<Value> {
    let event: Value = serde_json::from_slice(&read_cap(path, 2 * 1024 * 1024)?)?;
    let input = submission(&event)?;
    let mut inbox = Inbox {
        http: Http::new()?,
        token: None,
    };
    if apply {
        ensure(
            std::env::var("GITHUB_EVENT_NAME").as_deref() == Ok("issues")
                && std::env::var("GITHUB_REPOSITORY").as_deref() == Ok(REPO)
                && std::env::var("GITHUB_REF").as_deref() == Ok("refs/heads/main"),
            "Catalog main issues workflow required",
        )?;
        inbox.token = Some(
            std::env::var("GH_TOKEN")
                .map_err(|_| Error::Dependency("workflow credential missing".into()))?,
        );
    }
    let mode = if apply {
        Intake::Receive
    } else {
        Intake::Preview
    };
    let edition = match prepare(&input, mode, &inbox.http, &|path| {
        inbox.api("GET", path, None, false)
    })? {
        Prepared::Edition(edition) => edition,
        Prepared::PersonalUpload(handoff) => {
            return Ok(
                json!({"status":"personal_upload_required","publication":"not_performed","handoff":handoff}),
            )
        }
    };
    if !apply {
        return Ok(json!({"status":"verified","work":edition.work,"digest":sha(&edition.receipt)}));
    }
    let path = format!("issues/{}", input.issue);
    let issue = inbox.api("GET", &path, None, false)?;
    ensure(
        issue["user"]["id"] == input.person
            && issue["body"] == event["issue"]["body"]
            && issue["title"] == event["issue"]["title"]
            && issue["state"] == "open"
            && issue["pull_request"].is_null(),
        "notification was withdrawn or changed",
    )?;
    let result = inbox.publish(&edition)?;
    inbox.api(
        "PATCH",
        &path,
        Some(json!({"state":"closed","state_reason":"completed"})),
        false,
    )?;
    Ok(result)
}
