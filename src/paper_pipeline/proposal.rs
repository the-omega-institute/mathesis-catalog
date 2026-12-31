//! Reconstruct the pinned SDK packet from mathematical content. The operation
//! handle binds the reply to one request. It cannot override any host field.
use super::*;
use std::collections::BTreeSet;

pub(super) fn content_policy(run: &Value) -> Result<bool> {
    let resources = &run["resources"];
    let policy = s(&resources["policy"]);
    ensure(
        run["resources_sha256"] == sha(&packed(resources))
            && resources["policy_sha256"] == sha(policy.as_bytes()),
        "changed paper content policy",
    )?;
    Ok(uses_content_policy(resources))
}

pub(super) fn uses_content_policy(resources: &Value) -> bool {
    s(&resources["policy"]).lines().next() == Some("Mathesis paper source preparation policy v2")
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Content {
    schema: String,
    producer_operation: String,
    definitions: String,
    #[serde(default)]
    noncomputable: bool,
    proposition: String,
    clauses: Vec<Clause>,
    reading: Value,
    review_scope: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Clause {
    id: String,
    lean_fragment: String,
    anchor: Option<String>,
    excerpt: Option<String>,
}

fn fields(row: &Value, keys: &[&str], minimum: usize) -> Result<()> {
    ensure(
        object(row)?.len() == keys.len()
            && keys.iter().all(|k| {
                let value = s(&row[k]);
                value.trim().len() >= minimum && value.len() <= 30000
            }),
        "incomplete or unexpected paper content fields",
    )
}

// Cheap rejection before paying for an audit. Match the pinned verifier's
// root token boundaries even inside comments. The SDK still checks the full
// target, imports, review, audit and profile after the independent operation.
fn target(definitions: &str, proposition: &str, noncomputable: bool) -> Result<String> {
    ensure(!proposition.trim().is_empty(), "empty target proposition")?;
    for part in [definitions, proposition] {
        for token in part.split(|c: char| !c.is_alphanumeric() && c != '_') {
            if matches!(
                token,
                "namespace"
                    | "section"
                    | "end"
                    | "import"
                    | "wishpool_target_prop"
                    | "axiom"
                    | "constant"
                    | "opaque"
                    | "sorry"
                    | "sorryAx"
                    | "admit"
                    | "implemented_by"
                    | "extern"
                    | "unsafe"
                    | "macro"
                    | "macro_rules"
                    | "notation"
                    | "syntax"
                    | "elab"
                    | "elab_rules"
                    | "initialize"
                    | "init"
                    | "builtin_init"
                    | "builtin_initialize"
                    | "set_option"
                    | "run_cmd"
                    | "run_tac"
                    | "run_elab"
                    | "run_meta"
                    | "by_elab"
                    | "eval_expr"
                    | "attribute"
                    | "declare_syntax_cat"
                    | "export"
            ) {
                return Err(Error::Invalid(format!("forbidden construct: {token}")));
            }
        }
        ensure(
            !part.contains(['#', '«', '»', '\u{202e}'])
                && !part.contains("eval%")
                && !part.contains("skipKernelTC"),
            "unsupported Lean command or identifier",
        )?;
    }
    let mut lean = String::from("import Mathlib\n");
    if !definitions.is_empty() {
        ensure(
            definitions.split_whitespace().next_back() != Some("noncomputable"),
            "use the target modifier field",
        )?;
        lean.push_str(definitions);
        if !definitions.ends_with('\n') {
            lean.push('\n');
        }
    }
    if noncomputable {
        lean.push_str("noncomputable ");
    }
    lean.push_str("def wishpool_target_prop : Prop :=");
    if !proposition.starts_with(char::is_whitespace) {
        lean.push(' ');
    }
    lean.push_str(proposition);
    if !proposition.ends_with('\n') {
        lean.push('\n');
    }
    Ok(lean)
}

pub(super) fn assemble(run: &Value, bytes: &[u8]) -> Result<Value> {
    let content: Content = serde_json::from_slice(bytes)?;
    let input = &run["identity"]["intake"];
    let source = &input["source"];
    let manuscript = s(&run["source_bytes"]);
    let producer = operation_key(run, "proposal");
    let reviewer = operation_key(run, "audit");
    ensure(
        content.schema == "mathesis.paper-target-content.v1"
            && content.producer_operation == producer
            && !manuscript.is_empty()
            && source["sha256"] == sha(manuscript.as_bytes()),
        "paper content operation or manuscript differs",
    )?;
    let lean = target(
        &content.definitions,
        &content.proposition,
        content.noncomputable,
    )?;
    let digest = sha(lean.as_bytes());
    ensure(
        (1..=128).contains(&content.clauses.len()),
        "missing or excessive source clauses",
    )?;
    let mut ids = BTreeSet::new();
    let mut clauses = Vec::new();
    let mut total = 0;
    for clause in content.clauses {
        let excerpt = match (clause.anchor, clause.excerpt) {
            (Some(name), None) => {
                let bound: crate::whole_paper::BoundClause = serde_json::from_value(
                    run["whole_paper"]["candidate"]["clauses"][&name].clone(),
                )?;
                whole::check_anchor(source, manuscript, &bound)?;
                bound.quote
            }
            (None, Some(text)) if !text.is_empty() && manuscript.contains(&text) => text,
            _ => {
                return Err(Error::Invalid(
                    "expected one exact source anchor or excerpt".into(),
                ))
            }
        };
        total += excerpt.len();
        ensure(
            total <= CAP
                && !clause.id.trim().is_empty()
                && ids.insert(clause.id.clone())
                && !clause.lean_fragment.is_empty()
                && lean.contains(&clause.lean_fragment),
            "oversized, duplicate or unbound paper clause",
        )?;
        clauses.push(
            json!({"id":clause.id,"source":"source.md","excerpt":excerpt,
            "lean_fragment":clause.lean_fragment}),
        );
    }
    let mut scope = content.review_scope;
    let mut correspondence = object(&scope)?
        .get("correspondence")
        .cloned()
        .unwrap_or_default();
    fields(
        &correspondence,
        &[
            "source_statement",
            "definitions",
            "hypotheses",
            "conclusion",
            "correspondence",
            "scope",
        ],
        1,
    )?;
    scope.as_object_mut().unwrap().remove("correspondence");
    fields(
        &scope,
        &["domains", "boundary_cases", "nonvacuity", "dependencies"],
        1,
    )?;
    correspondence["reviewer"] = json!(reviewer);
    scope["correspondence"] = correspondence;
    scope["source_sha256"] = source["sha256"].clone();
    scope["target_digest"] = json!(digest);
    scope["preparer"] = json!(producer);
    scope["reviewer"] = json!(reviewer);
    for locale in ["en", "zh"] {
        let row = &content.reading[locale];
        ensure(!s(&row["title"]).trim().is_empty(), "missing reading title")?;
        for key in ["statement", "motivation", "credit", "contribution"] {
            let value = s(&row[key]);
            ensure(
                value.trim().len() >= 20 && value.len() <= 30000,
                "incomplete bilingual reading",
            )?;
        }
    }
    let proposal = json!({"schema":"mathesis.paper-target-proposal.v1","repository":input["repository"],
        "kind":input["kind"],"target_id":input["target_id"],"producer_operation":producer,
        "source":source,"source_digest":source["sha256"],"sources":{"source.md":{"sha256":source["sha256"]}},
        "environment":environment(run),"target":{"state":"preparing","lean":lean,"target_digest":digest},
        "clauses":clauses,"review_scope":scope,"reading":content.reading});
    whole::publication::reading(&proposal)?;
    ensure(
        packed(&proposal).len() <= CAP,
        "finalized paper proposal exceeds bound",
    )?;
    Ok(proposal)
}
