//! The host owns the operation identity. The independent auditor owns every
//! mathematical judgment, including requests for revision and reports of gaps.
use super::*;
use tempfile::NamedTempFile;

pub(super) fn binding(input: &Value, proposal_digest: &Value, key: &str) -> Value {
    json!({"schema":"mathesis.paper-target-audit.v1",
        "repository":input["repository"],"target_id":input["target_id"],
        "source_digest":input["source"]["sha256"],"proposal_digest":proposal_digest,
        "reviewer_operation":key})
}

fn strict_object(properties: Value) -> Result<Value> {
    let required = object(&properties)?.keys().collect::<Vec<_>>();
    Ok(json!({"type":"object", "additionalProperties":false,
        "properties":properties, "required":required}))
}

/// Only for a fresh local launch. Use the same checked inputs as the host
/// packet, without parsing manuscript text or changing frozen request bytes.
pub(super) fn local_schema(op: &Value, resources: &Value) -> Result<Option<NamedTempFile>> {
    let identity = &op["identity"];
    if identity["stage"] != "audit" || !proposal::uses_content_policy(resources) {
        return Ok(None);
    }
    let fixed = binding(
        &identity["input"],
        &identity["proposal_digest"],
        s(&op["key"]),
    );
    let mut properties = json!({});
    for (name, value) in object(&fixed)? {
        ensure(!s(value).is_empty(), "missing target audit binding")?;
        properties[name] = json!({"type":"string", "enum":[value]});
    }
    properties["disposition"] = json!({"type":"string","enum":["supported","revise"]});
    properties["omitted_source_clauses"] = json!({"type":"array","items":{"type":"string"}});
    properties["source_completeness_argument"] = json!({"type":"string"});
    let mut clause = json!({"clause":{"type":"string"},
        "verdict":{"type":"string","enum":["matches","gap"]}});
    for name in [
        "quantifiers",
        "definitions",
        "hypotheses",
        "conclusion",
        "boundary_cases",
        "nonvacuity",
        "dependencies",
        "scope_and_credit",
    ] {
        clause[name] = json!({"type":"string"});
    }
    properties["clauses"] = json!({"type":"array","items":strict_object(clause)?});
    let mut file = NamedTempFile::new()?;
    serde_json::to_writer(&mut file, &strict_object(properties)?)?;
    file.flush()?;
    Ok(Some(file))
}
